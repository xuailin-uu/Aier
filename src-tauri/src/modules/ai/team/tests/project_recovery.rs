use super::*;

#[test]
fn interrupted_work_continues_only_on_request_preserving_accepted_and_cancelled_steps() {
    let (mut s, _) = setup();
    let first = post(&mut s, "开发首页");
    let mut plan = plan_for(&s);
    plan["jobs"]
        .as_array_mut()
        .unwrap()
        .push(json!({"id":"hold","memberId":s.members[0].id,
        "goal":"暂不交付","acceptance":"保留","proof":"text","dependsOn":[]}));
    s.coordinate(&first, &plan.to_string()).unwrap();
    let turn = s.turn_mut(&first).unwrap();
    turn.status = "running".into();
    turn.jobs[0].status = "done".into();
    turn.jobs[0].report = "already checked".into();
    turn.jobs[1].status = "running".into();
    turn.jobs[1].run_ids.push("original".into());
    turn.jobs[3].status = "cancelled".into();
    super::super::scheduler::recover(turn);
    assert_eq!(turn.status, "partial");
    assert_eq!(turn.jobs[2].status, "blocked");
    let mut click = s.clone();
    click
        .change(TeamAction::Retry {
            turn_id: first.clone(),
            job_id: "ui".into(),
        })
        .unwrap();
    assert_eq!(click.turn(&first).unwrap().jobs[2].status, "queued");
    let resume = post(&mut s, "接着做，已经做完的不用重来");
    let action = json!({"mode":"control","action":"resume","taskId":first,"baseVersion":1});
    let mut cancelled = s.clone();
    cancelled.turn_mut(&first).unwrap().status = "cancelled".into();
    assert!(cancelled.coordinate(&resume, &action.to_string()).is_err());
    let outcome = s.coordinate(&resume, &action.to_string()).unwrap();
    assert_eq!(outcome.start, [first.clone()]);
    let t = s.turn(&first).unwrap();
    assert_eq!(
        t.jobs.iter().map(|j| j.status.as_str()).collect::<Vec<_>>(),
        ["done", "queued", "queued", "cancelled"]
    );
    assert_eq!(t.jobs[0].report, "already checked");
    assert_eq!(t.jobs[1].run_ids, ["original"]);
    assert_eq!(t.plan_revision, 1);
    assert!(s.turn(&resume).unwrap().task_id.is_none());
}

#[test]
fn targeted_rework_accepts_a_delta_or_an_exact_copy_but_cannot_replace_colleagues() {
    for explicit in [false, true] {
        for full in [false, true] {
            let (mut s, _) = setup();
            let first = post(&mut s, "开发首页");
            let plan = plan_for(&s);
            s.coordinate(&first, &plan.to_string()).unwrap();
            let t = s.turn_mut(&first).unwrap();
            t.status = "running".into();
            t.jobs[0].status = "running".into();
            t.jobs[0].run_ids.push("keep".into());
            t.jobs[1].status = "failed".into();
            t.jobs[2].status = "blocked".into();
            let person = plan["jobs"][1]["memberId"].as_str().unwrap();
            let key = post(
                &mut s,
                if explicit {
                    "@陈默 按照这份再做一遍，其他人照旧"
                } else {
                    "让陈默只改这一步，其他人继续"
                },
            );
            if explicit {
                s.turn_mut(&key).unwrap().mentions = vec![person.to_owned()];
            }
            let mut changed = plan["jobs"][1].clone();
            changed["goal"] = json!("用蓝色重做");
            let mut proposal = json!({"mode":"selected","memberIds":[person],"taskId":first,"baseVersion":1,
                "reason":"只改配色","jobs":[changed.clone()]});
            if full {
                proposal["jobs"] = plan["jobs"].clone();
                proposal["jobs"][1] = changed;
            }
            let mut wrong = proposal.clone();
            wrong["jobs"]
                .as_array_mut()
                .unwrap()
                .push(json!({"id":"illegal","memberId":s.members[0].id,
              "goal":"新任务","acceptance":"新验收","proof":"text","dependsOn":[]}));
            assert!(s.clone().coordinate(&key, &wrong.to_string()).is_err());
            let mut unrelated = plan["jobs"][0].clone();
            unrelated["goal"] = json!("替别人改动");
            wrong = proposal.clone();
            if full {
                wrong["jobs"][0] = unrelated;
            } else {
                wrong["jobs"].as_array_mut().unwrap().push(unrelated);
            }
            assert!(s.clone().coordinate(&key, &wrong.to_string()).is_err());
            let effects = s.coordinate(&key, &proposal.to_string()).unwrap();
            assert!(effects.revoke.is_empty());
            let t = s.turn(&key).unwrap();
            assert_eq!(t.plan_revision, 2);
            assert_eq!(t.jobs.len(), 3);
            let untouched = t.jobs.iter().find(|j| j.id == "copy").unwrap();
            assert_eq!(untouched.status, "inherited");
            assert_eq!(untouched.run_ids, ["keep"]);
            assert_eq!(
                t.jobs.iter().find(|j| j.id == "ui").unwrap().goal,
                "用蓝色重做"
            );
            assert_eq!(
                t.jobs.iter().find(|j| j.id == "review").unwrap().status,
                "queued"
            );
        }
    }
}

#[test]
fn revising_one_member_does_not_approve_stale_reviews_or_summon_others() {
    use super::super::cooperation::Request;
    for status in ["done", "running", "cancelled"] {
        let (mut s, _) = setup();
        let first = post(&mut s, "做个预订页");
        let mut plan = plan_for(&s);
        plan["jobs"][1]["dependsOn"] = json!(["copy"]);
        s.coordinate(&first, &plan.to_string()).unwrap();
        let t = s.turn_mut(&first).unwrap();
        t.status = "running".into();
        for j in &mut t.jobs {
            j.status = "done".into();
            j.report = "旧版已通过".into();
        }
        t.jobs[2].status = status.into();
        t.jobs[2].run_ids.push("old-review".into());
        let helper = t.jobs[0].member_id.clone();
        let member = t.jobs[1].member_id.clone();
        let next = post(&mut s, "让陈默只改这一步，其他人继续");
        let mut changed = plan["jobs"][1].clone();
        changed["goal"] = json!("增加日期可选范围");
        let proposal = json!({"mode":"selected","memberIds":[member],"taskId":first,"baseVersion":1,
            "reason":"只改一处","jobs":[changed]});
        let effect = s.coordinate(&next, &proposal.to_string()).unwrap();
        assert!(effect.revoke.is_empty());
        assert_eq!(s.turn(&first).unwrap().jobs[2].report, "旧版已通过");
        let t = s.turn_mut(&next).unwrap();
        let review = t.jobs.iter().find(|j| j.id == "review").unwrap();
        if status == "cancelled" {
            assert_eq!(review.status, "cancelled");
        } else {
            assert_eq!(review.status, "blocked");
            assert_eq!(review.report, RECHECK_DEPENDENCY);
            assert!(review.run_ids.is_empty());
        }
        let idx = t.jobs.iter().position(|j| j.id == "ui").unwrap();
        t.jobs[idx].status = "failed".into();
        t.jobs[idx].reply = "请协作".into();
        t.jobs[idx].run_ids.push("redo".into());
        assert!(
            t.collaborate(idx, Request::Help { member_id: helper })
                .is_err()
        );
        assert!(
            t.collaborate(
                idx,
                Request::Rework {
                    job_id: "copy".into()
                }
            )
            .is_err()
        );
        assert_eq!(t.jobs.len(), 3);
    }
}

#[test]
fn progress_and_handoff_use_the_actual_waiting_member_and_approved_dependencies() {
    use crate::modules::ai::agent_questions::QuestionSession;
    let (mut s, _) = setup();
    let first = post(&mut s, "做个预订页");
    let plan = plan_for(&s);
    s.coordinate(&first, &plan.to_string()).unwrap();
    let session=QuestionSession::new("q".into(),serde_json::from_value(json!([{
        "question":"是否保留旧版？","options":[{"label":"是","description":""},{"label":"否","description":""}]}])).unwrap()).unwrap();
    let t = s.turn_mut(&first).unwrap();
    t.plan_revision = 2;
    t.status = "running".into();
    t.jobs[0].status = "done".into();
    t.jobs[0].report = "文案版本一".into();
    t.jobs[1].status = "running".into();
    t.jobs[1].question = session.snapshot();
    t.jobs[1].report = "未核实结果".into();
    let prompt = prompts::member(t, &t.jobs[2]);
    let payload: Value = serde_json::from_str(prompt.lines().last().unwrap()).unwrap();
    for key in ["sharedSession", "sharedTerminal", "liveProjectView"] {
        assert_eq!(payload[key], false);
    }
    assert_eq!(payload["planVersion"], 2);
    assert_eq!(payload["assignments"][1]["awaitingDecision"], true);
    assert_eq!(
        payload["assignments"][2]["dependsOn"],
        json!(["copy", "ui"])
    );
    assert_eq!(payload["handoff"].as_array().unwrap().len(), 1);
    assert_eq!(payload["handoff"][0]["report"], "文案版本一");
    assert!(!prompt.contains("未核实结果"));
    let progress = post(&mut s, "项目现在的进度呢？");
    let answer = &s.turn(&progress).unwrap().summary;
    for expected in ["第 2 版", "已验收 1/3", "等你确认", "等前置步骤"] {
        assert!(answer.contains(expected), "{answer}");
    }
    assert!(s.turn(&first).unwrap().jobs[1].question.is_some());
}
