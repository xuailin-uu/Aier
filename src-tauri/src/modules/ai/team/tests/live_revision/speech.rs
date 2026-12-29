use super::*;

fn work(lead: &str, key: &str, goal: &str) -> Value {
    json!({"mode":"dispatch","leaderId":lead,"title":goal,"reason":"需要单独交付文稿","jobs":[
        {"id":key,"memberId":lead,"goal":goal,"acceptance":"交付一份可用的说明","proof":"text","dependsOn":[]}
    ]})
}

pub(super) fn record_dialogue(state: &TeamState) {
    for message in state.messages.iter().filter(|m| m.author.is_none()) {
        let owns = |turn_id: &str| state.turn(turn_id).is_ok_and(|t| t.source_id == message.id);
        let replies = state
            .messages
            .iter()
            .filter(|m| owns(&m.turn_id))
            .filter_map(|m| {
                m.author.as_ref().map(|author| {
                    json!({
                        "name":author.name, "position":author.position, "body":m.body,
                    })
                })
            })
            .collect::<Vec<_>>();
        if replies.is_empty() {
            continue;
        }
        let tools: usize = state
            .turns
            .iter()
            .filter(|t| t.source_id == message.id)
            .flat_map(|t| &t.jobs)
            .flat_map(|j| &j.attempts)
            .map(|m| m.tool_calls.len())
            .sum();
        eprintln!(
            "TEAM_SPEECH_CASE {}",
            json!({
                "source": message.id, "text":message.body, "replies":replies,
                "tasks":message.task_ids, "targets":message.target_ids,"tools":tools,
            })
        );
    }
}

fn assert_public(state: &TeamState, expected_tasks: usize, expected: &[&str]) {
    record_dialogue(state);
    let visible = state
        .messages
        .iter()
        .filter(|m| m.author.is_some())
        .map(|m| m.body.as_str())
        .collect::<Vec<_>>();
    assert_eq!(visible, expected);
    let tasks = state
        .turns
        .iter()
        .filter_map(|t| t.task_id.as_ref())
        .collect::<std::collections::HashSet<_>>();
    assert_eq!(tasks.len(), expected_tasks);
    assert!(
        state
            .turns
            .iter()
            .flat_map(|t| &t.jobs)
            .flat_map(|j| &j.attempts)
            .all(|m| m.tool_calls.is_empty())
    );
    eprintln!(
        "A06 turns={} messages={:?} tasks={} commands=0",
        state.turns.len(),
        visible,
        tasks.len()
    );
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
#[ignore = "bundled agent + isolated loopback model"]
async fn team_mixed_praise_has_one_goal_and_progress_only_reads_it() {
    let mut r = RoomRun::new().await;
    let lead = r.room.leader_id.clone();
    let id = r.send("干得不错，再把首页优化一下", vec![], None).await;
    r.plan(&id)
        .await
        .send(work(&lead, "home", "优化首页主标题与副标题"));
    let feedback = "谢谢！首页主标题和副标题都改好了。";
    let assignment = r.next().await;
    assert_eq!(assignment.data["jobId"], "home");
    assignment.done(feedback);
    let done = terminal(&r.team, &id).await;
    assert_eq!(done.status, "done");
    let task = done.task_id.unwrap();
    let inquiry = r.send("这项现在进度呢", vec![], None).await;
    let plan = r.plan(&inquiry).await;
    assert!(plan.data["publicHistory"].to_string().contains(&task));
    plan.send(json!({"mode":"reply","memberIds":[lead]}));
    let speech = r.next().await;
    assert!(!speech.has_tools);
    let history = speech.data["history"].to_string();
    assert!(history.contains(&task) && history.contains("done"));
    let status = "主标题和副标题都完成了。";
    speech.send(json!(status));
    assert!(terminal(&r.team, &inquiry).await.task_id.is_none());
    let state = r.team.snapshot(None).await.unwrap();
    assert_public(&state, 1, &[feedback, status]);
    assert_eq!(state.turn(&id).unwrap().status, "done");
    r.stop().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
#[ignore = "bundled agent + isolated loopback model"]
async fn team_discussion_honors_requested_speakers_without_fabricating_votes() {
    let mut r = RoomRun::new().await;
    let members = r.room.member_ids.clone();
    let id = r.send("大家怎么看？", vec![], None).await;
    r.plan(&id)
        .await
        .send(json!({"mode":"reply","memberIds":[members[1]]}));
    let first = r.next().await;
    assert_eq!(first.data["myMemberId"], members[1]);
    let lead_in = "我倾向于先做登录页。";
    first.send(json!(lead_in));
    assert!(terminal(&r.team, &id).await.task_id.is_none());
    let ask = r.send("请每个人各给一个意见", vec![], None).await;
    r.plan(&ask)
        .await
        .send(json!({"mode":"discuss","reason":"用户希望听到所有人自己的看法"}));
    let ideas = [
        "先验证登录链路。",
        "文案尽量精简。",
        "我想先解决移动端适配。",
    ];
    let mut seen = std::collections::HashSet::new();
    for _ in &members {
        let frame = r.next().await;
        let who = frame.data["myMemberId"].as_str().unwrap().to_owned();
        assert!(seen.insert(who.clone()));
        let index = members.iter().position(|s| s == &who).unwrap();
        assert!(frame.data.get("acceptance").is_none());
        frame.send(json!(ideas[index]));
    }
    assert!(terminal(&r.team, &ask).await.task_id.is_none());
    let state = r.team.snapshot(None).await.unwrap();
    assert!(state.turns.iter().all(|t| t.task_id.is_none()));
    let mut delivered = state
        .messages
        .iter()
        .filter(|m| m.author.is_some())
        .map(|m| m.body.as_str());
    assert_eq!(delivered.next(), Some(lead_in));
    let mut remainder = delivered.collect::<Vec<_>>();
    remainder.sort();
    let mut all = ideas;
    all.sort();
    assert_eq!(remainder, all);
    record_dialogue(&state);
    for message in state
        .messages
        .iter()
        .filter(|m| m.turn_id == ask && m.author.is_some())
    {
        let index = members
            .iter()
            .position(|id| id == &message.author.as_ref().unwrap().id)
            .unwrap();
        assert_eq!(message.body, ideas[index]);
    }
    eprintln!(
        "A06 discussion source={ask} firstSpeaker=1 requestedAll={} uniqueReplies={} tasks=0",
        members.len(),
        seen.len()
    );
    r.stop().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
#[ignore = "bundled agent + isolated loopback model"]
async fn team_full_delivery_stays_in_records_and_clarification_does_not_block_safe_work() {
    let mut r = RoomRun::new().await;
    let lead = r.room.leader_id.clone();
    let id = r.send("详细解释取舍，再给出完整报告", vec![], None).await;
    r.plan(&id)
        .await
        .send(work(&lead, "report", "交付取舍报告"));
    let detail = "先比较用户完成登录所需的步骤，再核对错误恢复及可访问性。\n".repeat(80)
        + "报告终段已保留。";
    let short = "建议保留邮箱验证码，完整对比在报告里。";
    let frame = r.next().await;
    frame.send(json!({"jobId":"report","reply":short,"summary":detail,"completed":true,"blocker":"","evidence":[]}));
    let done = terminal(&r.team, &id).await;
    assert_eq!(done.jobs[0].report, detail);
    assert_public(&r.team.snapshot(None).await.unwrap(), 1, &[short]);
    r.stop().await;

    let mut r = RoomRun::new().await;
    let lead = r.room.leader_id.clone();
    let id = r.send("删掉那个项目，同时整理当前说明", vec![], None).await;
    let question = "要删除的是哪个项目？";
    let safe = "当前说明已按使用步骤整理好。";
    r.plan(&id).await.send(json!({"mode":"bundle","actions":[{"mode":"clarify","question":question},work(&lead,"notes","只整理当前说明")]}));
    let frame = r.next().await;
    assert_eq!(frame.data["jobId"], "notes");
    assert_eq!(frame.data["goal"], "只整理当前说明");
    let branch = frame.data["turnId"].as_str().unwrap().to_owned();
    assert_ne!(branch, id);
    frame.done(safe);
    assert_eq!(terminal(&r.team, &branch).await.status, "done");
    let state = r.team.snapshot(None).await.unwrap();
    assert_eq!(state.turn(&id).unwrap().status, "clarify");
    assert_public(&state, 1, &[question, safe]);
    r.stop().await;
}

#[test]
fn team_rejects_malformed_and_duplicate_actions_without_polluting_history() {
    for raw in [
        json!({"mode":"bundle","actions":[]}),
        json!({"mode":"reply","memberIds":["unrelated"]}),
        json!({"mode":"reply","memberIds":[]}),
    ] {
        let (mut state, _) = setup();
        let id = post(&mut state, "请问最近进展怎么样？");
        let original = json!(&state);
        assert!(state.coordinate(&id, &raw.to_string()).is_err());
        assert_eq!(json!(state), original);
    }
    let (mut state, _) = setup();
    let id = post(&mut state, "还有需要我处理的事吗？");
    let one = &state.rooms[0].leader_id;
    let proposal = json!({"mode":"reply","memberIds":[one,one]});
    assert!(state.coordinate(&id, &proposal.to_string()).is_err());
    assert!(state.turn(&id).unwrap().task_id.is_none());
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
#[ignore = "bundled agent + isolated loopback model"]
async fn team_final_requests_distinguish_explicit_zero_and_false_from_unset_after_reopen() {
    use crate::modules::ai::domain::{GenerationDefaults, UpdateAiModelRequest};
    let mut r = RoomRun::new().await;
    let state = r.team.snapshot(None).await.unwrap();
    let model_id = &state.members[0].model_id;
    let member = r.room.member_ids[2].clone();
    let lead = r.room.leader_id.clone();
    for label in ["unset", "explicit", "reset"] {
        let mut model = r.ai.resolve_chat_model(Some(model_id)).await.unwrap();
        assert_eq!(model.model_id, "model-one");
        model.config.generation = GenerationDefaults::default();
        model.config.static_extra_body = json!({});
        let expected = if label == "explicit" {
            model.config.generation.temperature = Some(0.0);
            model.config.generation.presence_penalty = Some(0.0);
            model.config.generation.max_tokens = Some(763);
            model.config.static_extra_body = json!({"team_fixture":{"enabled":false,"level":0}});
            json!({"model":"model-one","temperature":0.0,"presence_penalty":0.0,"max_tokens":763,"team_fixture":{"enabled":false,"level":0}})
        } else {
            json!({"model":"model-one"})
        };
        let request = UpdateAiModelRequest {
            id: model.id,
            provider_id: model.provider_id,
            api_key_id: model.api_key_id,
            model_id: model.model_id,
            display_name: model.display_name,
            icon: model.icon,
            category: model.category,
            is_default: model.is_default,
            config: model.config,
        };
        r.ai.update_model(request).await.unwrap();
        if label == "reset" {
            r.team.shutdown();
            r.team.join().await;
            r.team = TeamService::new(
                &r.db,
                Arc::new(Semaphore::new(4)),
                TaskRegistry::default(),
                r.chat.clone(),
                r.ai.clone(),
                r.web.clone(),
            );
        }
        let id = r.send("请整理一份使用说明", vec![], None).await;
        let frame = r.plan(&id).await;
        let check = |settings: &Value| {
            assert_eq!(settings["model"], "model-one");
            if label == "explicit" {
                assert_eq!(settings["temperature"].as_f64(), Some(0.0));
                assert_eq!(settings["presence_penalty"].as_f64(), Some(0.0));
                assert_eq!(settings["max_tokens"], 763);
                assert_eq!(settings["team_fixture"], expected["team_fixture"]);
            }
            let keys = |v: &Value| {
                v.as_object()
                    .unwrap()
                    .keys()
                    .cloned()
                    .collect::<std::collections::BTreeSet<_>>()
            };
            assert_eq!(keys(settings), keys(&expected));
        };
        eprintln!("A04 {label} route {}", frame.settings);
        check(&frame.settings);
        let mut plan = work(&lead, "guide", "整理使用说明");
        plan["jobs"][0]["memberId"] = json!(member);
        frame.send(plan);
        let worker = r.next().await;
        assert!(worker.has_tools);
        assert_eq!(worker.data["myMemberId"], member);
        eprintln!("A04 {label} work {}", worker.settings);
        check(&worker.settings);
        worker.done("使用说明已整理。");
        assert_eq!(terminal(&r.team, &id).await.status, "done");
    }
    r.stop().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
#[ignore = "bundled agent + isolated loopback model"]
async fn team_member_expression_is_scoped_to_each_speaker_after_reopen() {
    let mut r = RoomRun::new().await;
    r.reopen_tomorrow().await;
    let replies = [
        (1, [true, false], "建议用浅色，文字更清楚。"),
        (
            2,
            [false, true],
            "浅色更合适。背景浅一点，正文的对比度更高。",
        ),
    ];
    for (idx, expected, reply) in replies {
        let speaker = r.room.member_ids[idx].clone();
        let id = r
            .send("背景用哪种更好？", vec![speaker.clone()], None)
            .await;
        r.plan(&id)
            .await
            .send(json!({"mode":"reply","memberIds":[speaker]}));
        let frame = r.next().await;
        assert_eq!(frame.data["myMemberId"], speaker);
        assert!(!frame.has_tools);
        assert_eq!(frame.style_guides, expected);
        frame.send(json!(reply));
        let turn = terminal(&r.team, &id).await;
        assert_eq!(turn.status, "done");
        assert!(turn.task_id.is_none());
    }
    let state = r.team.snapshot(None).await.unwrap();
    assert_public(&state, 0, &[replies[0].2, replies[1].2]);
    r.stop().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
#[ignore = "bundled agent + isolated loopback model"]
async fn team_invalid_reply_correction_keeps_original_message_and_creates_no_work() {
    let mut r = RoomRun::new().await;
    let text = "你们觉得怎么样？";
    let id = r.send(text, vec![], None).await;
    let initial = r.plan(&id).await;
    assert!(!initial.correcting_plan);
    initial.send(json!({"mode":"bundle","actions":[]}));
    let replacement = r.plan(&id).await;
    assert!(replacement.correcting_plan);
    let member = r.room.member_ids[1].clone();
    replacement.send(json!({"mode":"reply","memberIds":[member,member]}));
    let turn = terminal(&r.team, &id).await;
    assert_eq!(turn.status, "failed");
    assert!(!turn.summary.trim().is_empty());
    assert!(turn.task_id.is_none());
    assert!(turn.jobs.is_empty());
    let state = r.team.snapshot(None).await.unwrap();
    assert_eq!(state.messages.len(), 1);
    assert_eq!(state.messages[0].id, id);
    assert_eq!(state.messages[0].body, text);
    assert_public(&state, 0, &[]);
    r.stop().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
#[ignore = "bundled agent + isolated loopback model"]
async fn team_missing_quote_or_file_blocks_before_dispatch_and_keeps_draft_reusable() {
    let mut r = RoomRun::new().await;
    let before = r.team.snapshot(None).await.unwrap();
    let source = id();
    let target = r.room.member_ids[1].clone();
    let text = "接着上面的版本继续";
    for (quote_id, quote_file_id, file_ids, code, reason) in [
        (Some(id()), None, vec![], "ai.team_invalid", "被引用"),
        (
            Some(id()),
            Some(id()),
            vec![],
            "ai.team_file_unavailable",
            "群文件",
        ),
        (None, None, vec![id()], "ai.team_file_unavailable", "群文件"),
    ] {
        let err = r
            .team
            .change(TeamAction::Send {
                id: source.clone(),
                room_id: r.room.id.clone(),
                generation: r.room.generation,
                text: text.into(),
                mentions: vec![],
                materials: vec![],
                file_ids,
                quote_id,
                quote_file_id,
            })
            .await
            .unwrap_err();
        assert_eq!(err.code, code);
        assert!(err.message.contains(reason));
        let after = r.team.snapshot(None).await.unwrap();
        assert_eq!(after.revision, before.revision);
        assert!(after.messages.is_empty() && after.turns.is_empty());
        assert!(r.inbox.is_empty());
    }
    r.team
        .change(TeamAction::Send {
            id: source.clone(),
            room_id: r.room.id.clone(),
            generation: r.room.generation,
            text: "改为说明首页设计的取舍".into(),
            mentions: vec![],
            materials: vec![],
            file_ids: vec![],
            quote_id: None,
            quote_file_id: None,
        })
        .await
        .unwrap();
    let plan = r.plan(&source).await;
    assert!(!plan.data.to_string().contains(text));
    plan.send(json!({"mode":"reply","memberIds":[target]}));
    let answer = r.next().await;
    assert!(!answer.data.to_string().contains(text));
    let result = "首页先突出搜索，常用操作也能一眼找到。";
    answer.send(json!(result));
    assert!(terminal(&r.team, &source).await.task_id.is_none());
    let state = r.team.snapshot(None).await.unwrap();
    assert_eq!(state.turns.len(), 1);
    assert_eq!(state.messages.len(), 2);
    assert_public(&state, 0, &[result]);
    r.stop().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
#[ignore = "bundled agent + isolated loopback model"]
async fn team_two_mentioned_colleagues_reply_once_without_a_task_or_a_leader_echo() {
    let mut r = RoomRun::new().await;
    let selected = r.room.member_ids[1..].to_vec();
    assert_eq!(selected.len(), 2);
    let id = r.send("各说一句你们的看法", selected.clone(), None).await;
    r.plan(&id)
        .await
        .send(json!({"mode":"reply","memberIds":selected}));
    let mut delivered = HashSet::new();
    let opinions = ["我会先把搜索放到首屏。", "我更看重搜索结果出来的速度。"];
    for _ in &selected {
        let frame = r.next().await;
        assert!(!frame.has_tools);
        let speaker = frame.data["myMemberId"].as_str().unwrap();
        let index = selected.iter().position(|id| id == speaker).unwrap();
        assert!(delivered.insert(speaker.to_owned()));
        frame.send(json!(opinions[index]));
    }
    let end = terminal(&r.team, &id).await;
    assert!(end.task_id.is_none());
    let state = r.team.snapshot(None).await.unwrap();
    assert_eq!(state.turns.len(), 1);
    assert_eq!(state.messages.len(), 3);
    let source = state.messages.iter().find(|m| m.id == id).unwrap();
    assert!(source.task_ids.is_empty());
    assert_eq!(
        source.target_ids.iter().cloned().collect::<HashSet<_>>(),
        delivered
    );
    for (index, member) in selected.iter().enumerate() {
        let reply = state
            .messages
            .iter()
            .find(|m| m.author.as_ref().is_some_and(|a| &a.id == member))
            .unwrap();
        assert_eq!(reply.body, opinions[index]);
        assert!(reply.task_ids.is_empty());
        assert!(source.receipts.iter().any(|read| &read.member_id == member));
    }
    record_dialogue(&state);
    r.stop().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
#[ignore = "isolated loopback model"]
async fn team_conversation_uses_plain_member_words_without_work_fields_or_synthesis() {
    let mut r = RoomRun::new().await;
    let member = r.room.member_ids[1].clone();
    let cases = [
        (
            "Rust开发怎么样",
            "我会用它做桌面工具。性能很好，刚上手要花点时间理解借用。",
        ),
        ("干的不错", "谢谢认可！"),
    ];
    for (question, answer) in cases {
        let id = r.send(question, vec![], None).await;
        r.plan(&id)
            .await
            .send(json!({"mode":"reply","memberIds":[member]}));
        let frame = r.next().await;
        assert_eq!(frame.data["request"], question);
        assert_eq!(frame.data["teamSourceId"], id);
        assert_eq!(frame.data["myMemberId"], member);
        assert!(!frame.has_tools);
        for field in [
            "jobId",
            "goal",
            "proof",
            "acceptance",
            "assignments",
            "planVersion",
        ] {
            assert!(frame.data.get(field).is_none(), "普通发言不应携带 {field}");
        }
        frame.send(json!(answer));
        let end = terminal(&r.team, &id).await;
        assert_eq!(end.status, "done");
        assert_eq!(end.summary, answer);
        assert_eq!(end.usage.len(), 2);
    }
    let state = r.team.snapshot(None).await.unwrap();
    assert_public(&state, 0, &[cases[0].1, cases[1].1]);
    r.stop().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
#[ignore = "bundled agent + isolated loopback model"]
async fn team_summary_never_republishes_a_visible_answer_in_the_same_turn() {
    let mut r = RoomRun::new().await;
    let lead = r.room.leader_id.clone();
    let other = r
        .room
        .member_ids
        .iter()
        .find(|id| **id != lead)
        .unwrap()
        .clone();
    let id = r
        .send("分别写出标题和副标题，再合并成一句。", vec![], None)
        .await;
    r.plan(&id).await.send(json!({"mode":"dispatch","leaderId":lead,"title":"合并文案",
        "reason":"分别撰写再合并","synthesize":true,"jobs":[
            {"id":"title","memberId":lead,"goal":"标题","acceptance":"完整标题","proof":"text","dependsOn":[]},
            {"id":"subtitle","memberId":other,"goal":"副标题","acceptance":"完整副标题","proof":"text","dependsOn":[]}
        ]}));
    let title = "共享日历";
    let subtitle = "我建议用「随时查看团队的空闲时间」。";
    for _ in 0..2 {
        let frame = r.next().await;
        let answer = match frame.data["jobId"].as_str() {
            Some("title") => title,
            Some("subtitle") => subtitle,
            other => panic!("意外的工作步骤 {other:?}"),
        };
        frame.done(answer);
    }
    let synthesis = r.next().await;
    assert_eq!(synthesis.data["reports"].as_array().unwrap().len(), 2);
    synthesis.send(json!({"summary":format!("  {subtitle}\n")}));
    let done = terminal(&r.team, &id).await;
    assert_eq!(done.status, "done");
    assert_eq!(done.summary, subtitle);
    let state = r.team.snapshot(None).await.unwrap();
    let replies = state
        .messages
        .iter()
        .filter(|m| m.author.is_some())
        .map(|m| m.body.as_str())
        .collect::<Vec<_>>();
    assert_eq!(replies.len(), 2);
    assert!(replies.contains(&title) && replies.contains(&subtitle));
    r.stop().await;
}
