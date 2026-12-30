mod live_revision;
mod project_recovery;
use super::*;
use crate::{
    infrastructure::{
        database::Persistence, protection::TestDataProtector,
        web_search_repository::WebSearchRepository,
    },
    modules::{ai::chat::agent_tests::fixture, web_search::WebSearchService},
    tasks::TaskRegistry,
};
use http_body_util::{BodyExt, Full};
use hyper::{
    Request, Response,
    body::{Bytes, Incoming},
    server::conn::http1,
    service::service_fn,
};
use hyper_util::rt::TokioIo;
use serde_json::{Value, json};
use std::{
    sync::{
        Arc,
        atomic::{AtomicUsize, Ordering},
    },
    time::Duration,
};
use tokio::sync::{Barrier, Semaphore};

fn id() -> String {
    uuid::Uuid::new_v4().to_string()
}
pub(super) fn setup() -> (TeamState, TeamAction) {
    let mut state = TeamState::default();
    for name in ["林夏", "小满", "陈默"] {
        state
            .change(TeamAction::SaveMember {
                member: TeamMember {
                    id: id(),
                    name: name.into(),
                    position: format!("{name}岗位"),
                    model_id: id(),
                    ..Default::default()
                },
            })
            .unwrap();
    }
    let ids: Vec<_> = state.members.iter().map(|m| m.id.clone()).collect();
    let room_id = id();
    state
        .change(TeamAction::SaveRoom {
            room: TeamRoom {
                id: room_id.clone(),
                name: "工作组".into(),
                leader_id: ids[0].clone(),
                member_ids: ids.clone(),
                ..Default::default()
            },
        })
        .unwrap();
    (
        state,
        TeamAction::Send {
            id: id(),
            room_id,
            text: "@小满 @陈默 分别给出意见".into(),
            mentions: ids[1..].to_vec(),
            materials: vec!["仅限被点名成员".into()],
            generation: 0,
            file_ids: vec![],
            quote_id: None,
            quote_file_id: None,
        },
    )
}
#[test]
fn team_member_selection_defaults_to_all_and_rejects_invalid_ids() {
    let (mut state, _) = setup();
    let mut legacy = json!(&state.members[0]);
    legacy.as_object_mut().unwrap().remove("skillIds");
    legacy.as_object_mut().unwrap().remove("mcpPluginIds");
    let mut member: TeamMember = serde_json::from_value(legacy).unwrap();
    assert_eq!(member.skill_ids, None);
    assert_eq!(member.mcp_plugin_ids, None);
    for ids in [
        vec!["sample"],
        vec!["project/../secret"],
        vec!["user/a", "user/a"],
    ] {
        member.skill_ids = Some(ids.into_iter().map(String::from).collect());
        assert!(
            state
                .change(TeamAction::SaveMember {
                    member: member.clone()
                })
                .is_err()
        );
    }
    member.skill_ids = Some(vec!["user/a".into(), "project/a".into()]);
    member.mcp_plugin_ids = Some(vec!["../foreign".into()]);
    assert!(
        state
            .change(TeamAction::SaveMember {
                member: member.clone()
            })
            .is_err()
    );
    member.mcp_plugin_ids = Some(vec![]);
    state.change(TeamAction::SaveMember { member }).unwrap();
}

#[test]
fn team_deduplicates_messages_and_rejects_scope_changes() {
    let (mut s, send) = setup();
    let mut bad = send.clone();
    if let TeamAction::Send { mentions, .. } = &mut bad {
        mentions.push(id());
    }
    assert!(s.change(bad).is_err());
    assert!(s.change(send.clone()).unwrap().is_some());
    assert!(s.change(send).unwrap().is_none());
    assert_eq!(s.turns.len(), 1);
    let mut r = s.rooms[0].clone();
    r.member_ids.pop();
    assert!(s.change(TeamAction::SaveRoom { room: r }).is_err());
    assert!(
        s.change(TeamAction::DeleteMember {
            member_id: s.members[1].id.clone()
        })
        .is_err()
    );
    assert!(serde_json::from_value::<TeamAction>(json!({"kind":"send","roomId":"r","text":"x","id":"t","mode":"discuss","mentions":[],"materials":[]})).is_err());
}
#[test]
fn team_removes_manual_accept_and_retry_preserves_prior_receipt_ids() {
    let (mut s, send) = setup();
    let id = s.change(send).unwrap().unwrap();
    let t = s.turn_mut(&id).unwrap();
    t.jobs = vec![
        TeamJob {
            id: "a".into(),
            status: "waiting".into(),
            ..Default::default()
        },
        TeamJob {
            id: "b".into(),
            status: "done".into(),
            ..Default::default()
        },
    ];
    t.status = "waiting".into();
    assert!(
        serde_json::from_value::<TeamAction>(json!({"kind":"accept","turnId":id,"jobId":"a"}))
            .is_err()
    );
    s.change(TeamAction::Cancel {
        turn_id: id.clone(),
    })
    .unwrap();
    s.turn_mut(&id).unwrap().jobs[0]
        .run_ids
        .push("original".into());
    s.change(TeamAction::Retry {
        turn_id: id.clone(),
        job_id: "a".into(),
    })
    .unwrap();
    let turn = s.turn(&id).unwrap();
    assert_eq!(turn.jobs[0].run_ids, ["original"]);
    assert_eq!(turn.jobs[1].status, "done");
}
struct Endpoint {
    members: Vec<String>,
    counts: [AtomicUsize; 3],
    overlap: Barrier,
    praise: AtomicUsize,
}
impl Endpoint {
    async fn respond(
        &self,
        request: Request<Incoming>,
    ) -> Result<Response<Full<Bytes>>, std::convert::Infallible> {
        let body: Value =
            serde_json::from_slice(&request.into_body().collect().await.unwrap().to_bytes())
                .unwrap();
        let messages = body["messages"].to_string();
        let text = if messages.contains("干得不错") {
            assert!(!messages.contains("仅限被点名成员"));
            assert!(messages.contains("已审阅资料"));
            assert!(body.get("tools").is_none());
            self.praise.fetch_add(1, Ordering::SeqCst);
            if messages.contains("你负责识别当前用户") {
                json!({"mode":"reply","memberIds":[self.members[0]]})
            } else {
                assert!(messages.contains("先给结论"));
                assert!(messages.contains("只输出用户应该"));
                json!("谢谢你的肯定，我很高兴能帮上忙！")
            }
        } else if messages.contains("你负责识别当前用户") {
            assert!(!messages.contains("仅限被点名成员"));
            assert!(body.get("tools").is_none());
            self.counts[0].fetch_add(1, Ordering::SeqCst);
            let jobs:Vec<_>=self.members.iter().enumerate().map(|(i,id)|json!({"id":format!("j{i}"),"memberId":id,"goal":"独立给出意见","acceptance":"提供观点","dependsOn":[],"proof":"text"})).collect();
            json!({"mode":"selected","reason":"用户点名","memberIds":self.members,"jobs":jobs})
        } else {
            assert!(messages.contains("仅限被点名成员"), "不是有效的成员请求");
            let data = body["messages"]
                .as_array()
                .unwrap()
                .iter()
                .rev()
                .filter(|entry| entry["role"] == "user")
                .flat_map(|entry| {
                    let content = &entry["content"];
                    content.as_str().into_iter().chain(
                        content
                            .as_array()
                            .into_iter()
                            .flatten()
                            .filter_map(|part| part["text"].as_str()),
                    )
                })
                .flat_map(str::lines)
                .filter_map(|line| serde_json::from_str::<Value>(line).ok())
                .find(|doc| doc["myMemberId"].is_string() && doc["teamSourceId"].is_string())
                .expect("请求必须携带真实发言人和来源");
            let index = self
                .members
                .iter()
                .position(|member| Some(member.as_str()) == data["myMemberId"].as_str())
                .unwrap();
            assert_eq!(data["jobId"], format!("j{index}"));
            let tools = body["tools"].as_array().unwrap();
            let has_skill = tools
                .iter()
                .any(|tool| matches!(tool["function"]["name"].as_str(), Some("skill" | "skills")));
            assert_eq!(has_skill, index == 0);
            let attempt = self.counts[index + 1].fetch_add(1, Ordering::SeqCst);
            if attempt == 0 {
                self.overlap.wait().await;
            }
            let ok = index == 0 || attempt > 0;
            json!({"jobId":format!("j{index}"),"summary":"已审阅资料","completed":ok,"blocker":if ok{""}else{"缺少资料"},"evidence":[]})
        };
        let first = json!({"id":"mock","object":"chat.completion.chunk","created":1,"model":"model-one","choices":[{"index":0,"delta":{"role":"assistant","content":text.as_str().map(str::to_owned).unwrap_or_else(||text.to_string())},"finish_reason":null}]});
        let last = json!({"id":"mock","object":"chat.completion.chunk","created":1,"model":"model-one","choices":[{"index":0,"delta":{},"finish_reason":"stop"}],"usage":{"prompt_tokens":100,"completion_tokens":10,"total_tokens":110}});
        Ok(Response::builder()
            .header("content-type", "text/event-stream")
            .body(Full::new(Bytes::from(format!(
                "data: {first}\n\ndata: {last}\n\ndata: [DONE]\n\n"
            ))))
            .unwrap())
    }
}
async fn terminal(service: &TeamService, id: &str) -> TeamTurn {
    let wait = async {
        loop {
            let snapshot = service.snapshot(None).await.unwrap();
            let t = snapshot.turn(id).unwrap();
            if !active(&t.status) {
                return t.clone();
            }
            tokio::time::sleep(Duration::from_millis(40)).await;
        }
    };
    match tokio::time::timeout(Duration::from_secs(60), wait).await {
        Ok(t) => t,
        Err(_) => panic!(
            "timed out: {:?}",
            service.snapshot(None).await.unwrap().turn(id)
        ),
    }
}
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
#[ignore = "requires bundled Agent runtime and loopback model endpoint"]
async fn team_selected_members_overlap_retry_and_reopen() {
    let (state, send) = setup();
    let endpoint = Arc::new(Endpoint {
        members: state.rooms[0].member_ids[1..].to_vec(),
        counts: Default::default(),
        overlap: Barrier::new(2),
        praise: AtomicUsize::new(0),
    });
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let base = format!("http://{}/v1", listener.local_addr().unwrap());
    let handler = endpoint.clone();
    let server = tokio::spawn(async move {
        let mut running = tokio::task::JoinSet::new();
        while let Ok((stream, _)) = listener.accept().await {
            let ep = handler.clone();
            running.spawn(async move {
                let _ = http1::Builder::new()
                    .serve_connection(
                        TokioIo::new(stream),
                        service_fn(move |req| {
                            let ep = ep.clone();
                            async move { ep.respond(req).await }
                        }),
                    )
                    .await;
            });
        }
    });
    let (_dir, chat, ai, model, _) = fixture(&base).await;
    let db = Persistence::for_test(
        &_dir.path().join("catalog.sqlite"),
        Arc::new(TestDataProtector),
    )
    .await;
    let web = Arc::new(WebSearchService::new(WebSearchRepository::from_persistence(&db)).unwrap());
    let service = || {
        TeamService::new(
            &db,
            Arc::new(Semaphore::new(4)),
            TaskRegistry::default(),
            chat.clone(),
            ai.clone(),
            web.clone(),
        )
    };
    let team = service();
    for mut member in state.members {
        member.model_id = model.id.clone();
        if member.id == endpoint.members[0] {
            member.style = "简短干练".into();
        }
        if member.id == endpoint.members[1] {
            member.skill_ids = Some(vec![]);
            member.mcp_plugin_ids = Some(vec![]);
        }
        team.change(TeamAction::SaveMember { member })
            .await
            .unwrap();
    }
    team.change(TeamAction::SaveRoom {
        room: TeamRoom {
            version: 0,
            ..state.rooms[0].clone()
        },
    })
    .await
    .unwrap();
    let turn = team.change(send.clone()).await.unwrap().turns[0].id.clone();
    team.change(send).await.unwrap();
    let initial = terminal(&team, &turn).await;
    assert_eq!(initial.status, "partial", "{initial:?}");
    assert_eq!(initial.jobs[0].status, "done", "{initial:?}");
    let mut changed = team.snapshot(None).await.unwrap().members[2].clone();
    changed.skill_ids = None;
    team.change(TeamAction::SaveMember { member: changed })
        .await
        .unwrap();
    team.change(TeamAction::Retry {
        turn_id: turn.clone(),
        job_id: "j1".into(),
    })
    .await
    .unwrap();
    let result = terminal(&team, &turn).await;
    assert_eq!(result.status, "done", "{result:?}");
    team.shutdown();
    team.join().await;
    let repo = crate::infrastructure::ai_team_repository::TeamRepository::new(
        &db,
        Arc::new(Semaphore::new(4)),
    );
    let mut before_commit = repo.read().await.unwrap();
    let pending = before_commit.turn_mut(&turn).unwrap();
    let last = pending.jobs[1].run_ids.last().unwrap().clone();
    pending.status = "running".into();
    pending.jobs[1].status = "running".into();
    pending.jobs[1].reply.clear();
    pending.jobs[1].report.clear();
    pending.usage.retain(|u| u.run_id != last);
    assert_eq!(
        before_commit.messages.last().unwrap().run_id.as_ref(),
        Some(&last)
    );
    before_commit.messages.pop();
    before_commit.messages[0]
        .receipts
        .retain(|r| r.member_id != endpoint.members[1]);
    before_commit.notes.clear();
    let saved = before_commit.revision;
    before_commit.revision += 1;
    repo.write(&before_commit, saved).await.unwrap();
    let restored = service();
    let snapshot = restored.snapshot(None).await.unwrap();
    assert_eq!(snapshot.turn(&turn).unwrap().status, "done");
    assert_eq!(
        snapshot
            .messages
            .iter()
            .filter(|m| m.run_id.as_ref() == Some(&last))
            .count(),
        1
    );
    assert_eq!(snapshot.notes.len(), 1);
    let committed = repo.read().await.unwrap();
    assert_eq!(committed.revision, saved + 2);
    assert_eq!(committed.turn(&turn).unwrap().status, "done");
    assert_eq!(committed.messages.len(), snapshot.messages.len());
    let jobs = &snapshot.turn(&turn).unwrap().jobs;
    assert_eq!(jobs[0].attempts.len(), 1);
    assert_eq!(jobs[1].attempts.len(), 2);
    for j in jobs {
        for run in &j.run_ids {
            assert!(chat.conversation(run).await.is_err());
        }
    }
    assert_eq!(
        endpoint.counts.each_ref().map(|c| c.load(Ordering::SeqCst)),
        [1, 1, 2]
    );
    let chat_id = id();
    let action = TeamAction::Send {
        id: chat_id.clone(),
        room_id: snapshot.rooms[0].id.clone(),
        text: "干得不错".into(),
        mentions: vec![],
        materials: vec![],
        generation: 0,
        file_ids: vec![],
        quote_id: None,
        quote_file_id: None,
    };
    let (first, second) = tokio::join!(restored.change(action.clone()), restored.change(action));
    first.unwrap();
    second.unwrap();
    let reply = terminal(&restored, &chat_id).await;
    assert_eq!(reply.status, "done", "{reply:?}");
    assert_eq!(reply.mode, "reply");
    assert!(reply.task_id.is_none());
    assert_eq!(reply.usage.len(), 2, "{reply:?}");
    assert_eq!(endpoint.praise.load(Ordering::SeqCst), 2);
    let after = restored.snapshot(None).await.unwrap();
    assert_eq!(after.notes.len(), 1);
    assert!(
        after.notes[0]
            .history
            .last()
            .unwrap()
            .text
            .contains("已完成")
    );
    assert!(
        !after.notes[0]
            .history
            .last()
            .unwrap()
            .text
            .contains("缺少资料")
    );
    let original = after.messages.iter().find(|m| m.id == turn).unwrap();
    assert_eq!(
        original.receipts.len(),
        2,
        "{:?}",
        snapshot.turn(&turn).unwrap().usage
    );
    assert_eq!(
        after.turns.iter().filter(|t| t.task_id.is_some()).count(),
        1
    );
    let chat_messages = after
        .messages
        .iter()
        .filter(|m| m.turn_id == chat_id)
        .collect::<Vec<_>>();
    assert_eq!(chat_messages.len(), 2);
    assert_eq!(chat_messages[0].receipts.len(), 1, "{:?}", reply.usage);
    let proof = &chat_messages[0].receipts[0].request_id;
    assert!(reply.usage.iter().any(|u| u.phase == "reply"
        && u.status == "completed"
        && &u.request_id == proof
        && u.source_proof.is_some()));
    assert_eq!(
        chat_messages[0].target_ids,
        vec![endpoint.members[0].clone()]
    );
    assert_eq!(chat_messages[1].body, "谢谢你的肯定，我很高兴能帮上忙！");
    assert_eq!(
        chat_messages[1].author.as_ref().unwrap().id,
        endpoint.members[0]
    );
    eprintln!(
        "loopback: 2 planning + 3 work + 1 reply, one task, one note, verified targets, style, previous report, tool visibility and clean speech"
    );
    restored.shutdown();
    restored.join().await;
    let mut persisted = repo.read().await.unwrap();
    let previous = persisted.revision;
    let unavailable = persisted.turn_mut(&chat_id).unwrap();
    let used = unavailable
        .usage
        .iter()
        .find(|r| r.request_id == *proof)
        .unwrap()
        .clone();
    unavailable.usage.retain(|row| row.run_id != used.run_id);
    unavailable.pending_usage.push(TeamUsageLookup {
        run_id: used.run_id.clone(),
        member_id: used.member_id.clone(),
        phase: used.phase.clone(),
    });
    persisted
        .messages
        .iter_mut()
        .find(|m| m.id == chat_id)
        .unwrap()
        .receipts
        .clear();
    persisted.revision += 1;
    repo.write(&persisted, previous).await.unwrap();
    for _ in 0..2 {
        let restarted = service();
        let recovered = restarted.snapshot(None).await.unwrap();
        let original = recovered.messages.iter().find(|m| m.id == chat_id).unwrap();
        assert_eq!(original.receipts.len(), 1);
        assert_eq!(original.receipts[0].at, used.created_at);
        assert_eq!(original.receipts[0].request_id, used.request_id);
        assert_eq!(recovered.messages.len(), after.messages.len());
        assert_eq!(recovered.revision, previous + 2);
        assert!(recovered.turn(&chat_id).unwrap().pending_usage.is_empty());
        assert_eq!(endpoint.praise.load(Ordering::SeqCst), 2);
        restarted.shutdown();
        restarted.join().await;
    }
    eprintln!(
        "two reopens: original physical request, original timestamp, one receipt, zero new model calls"
    );
    chat.shutdown();
    chat.wait_for_shutdown().await;
    server.abort();
    let _ = server.await;
}

#[tokio::test]
async fn team_stored_state_reopens_with_live_fields_detached_and_rejects_stale_writes() {
    use crate::infrastructure::ai_team_repository::TeamRepository;
    let dir = tempfile::tempdir().unwrap();
    let db =
        Persistence::for_test(&dir.path().join("team.sqlite"), Arc::new(TestDataProtector)).await;
    let repo = TeamRepository::new(&db, Arc::new(Semaphore::new(1)));
    let (mut state, send) = setup();
    state.members[0].skill_ids = Some(vec!["user/a".into()]);
    state.members[0].mcp_plugin_ids = Some(vec![]);
    state.change(send).unwrap();
    state.members[0].skill_ids = Some(vec![]);
    state.members[0].mcp_plugin_ids = Some(vec!["plugin-1".into()]);
    state.revision = 1;
    state.turns[0]
        .history
        .push("derived private context".into());
    repo.write(&state, 0).await.unwrap();
    let reopened = repo.read().await.unwrap();
    assert_eq!(reopened.revision, 1);
    assert_eq!(reopened.members[0].skill_ids, Some(vec![]));
    assert_eq!(
        reopened.members[0].mcp_plugin_ids,
        Some(vec!["plugin-1".into()])
    );
    assert_eq!(
        reopened.turns[0].roster[0].skill_ids,
        Some(vec!["user/a".into()])
    );
    assert_eq!(reopened.turns[0].roster[0].mcp_plugin_ids, Some(vec![]));
    assert!(reopened.turns[0].history.is_empty());
    assert_eq!(reopened.turns[0].text, state.turns[0].text);
    assert_eq!(
        repo.write(&state, 0).await.unwrap_err().code,
        "ai.team_changed"
    );
}

#[test]
fn team_shares_public_handoffs_but_excludes_private_work_and_other_projects() {
    let (mut s, msg) = setup();
    let first = s.change(msg).unwrap().unwrap();
    let t = s.turn_mut(&first).unwrap();
    t.mode = "selected".into();
    t.status = "done".into();
    t.summary = "成员的私有验收底稿".into();
    t.jobs = vec![TeamJob {
        member_id: t.roster[1].id.clone(),
        report: "成员私有方法".into(),
        ..Default::default()
    }];
    let t = t.clone();
    s.append_reply(&t, &t.roster[1], "公开结论", "run", &[])
        .unwrap();
    let mut next = t.clone();
    next.id = id();
    next.source_id = next.id.clone();
    next.mentions = vec![t.roster[2].id.clone()];
    s.prepare_context(&mut next);
    let prompt = prompts::plan(&next);
    assert!(prompt.contains("公开结论"));
    assert!(!prompt.contains("成员私有方法") && !prompt.contains("成员的私有验收底稿"));
    next.project_id = Some(id());
    s.prepare_context(&mut next);
    assert!(next.history.is_empty());
    next.project_id = t.project_id.clone();
    next.room_id = id();
    s.prepare_context(&mut next);
    assert!(next.history.is_empty());
}

#[test]
fn team_public_clarification_is_preserved_in_the_next_turn_and_quoted_by_id() {
    let (mut state, send) = setup();
    let first = state.change(send.clone()).unwrap().unwrap();
    let t = state.turn_mut(&first).unwrap();
    routing::apply_plan(t, r#"{"mode":"clarify","question":"需要哪份内部材料？"}"#).unwrap();
    let t = t.clone();
    state
        .append_reply(&t, &t.roster[1], &t.summary, "request", &[])
        .unwrap();
    let reply = state.messages.last().unwrap().id.clone();
    let mut next = send;
    if let TeamAction::Send {
        id: msg,
        text,
        mentions,
        quote_id,
        ..
    } = &mut next
    {
        *msg = id();
        *text = "昨天的那份".into();
        mentions.clear();
        *quote_id = Some(reply.clone());
    }
    let id = state.change(next).unwrap().unwrap();
    let follow = state.turn(&id).unwrap();
    assert!(follow.context_ids.contains(&reply));
    assert!(prompts::plan(follow).contains("需要哪份内部材料"));
    assert!(prompts::member(follow, &TeamJob::default()).contains("需要哪份内部材料"));
    assert!(follow.task_id.is_none());
}

const V1: &[u8] = include_bytes!("../../../../../test/fixtures/ai-team/legacy.json");

#[test]
fn team_legacy_position_recovers_only_matching_titles_and_preserves_prompts() {
    for (role, explicit, expected) in [
        ("产品经理\n\n你是一名产品经理，负责需求。", "", "产品经理"),
        ("前端开发\r\n\r\n你是一名前端开发工程师。", "", "前端开发"),
        ("UI 美工\n\n你是一名 UI 视觉设计师。", "", "UI 美工"),
        ("测试工程师\n\n你是一名测试工程师。", "质量主管", "质量主管"),
        ("仅供内部使用\n\n你是一名运维工程师。", "", ""),
        ("你是一名产品经理，负责需求。", "", ""),
    ] {
        let mut raw: Value = serde_json::from_slice(V1).unwrap();
        raw["members"][0]["role"] = json!(role);
        raw["members"][0]["position"] = json!(explicit);
        let data = TeamState::decode(&serde_json::to_vec(&raw).unwrap()).unwrap();
        assert_eq!(data.members[0].position, expected);
        assert_eq!(data.members[0].role, role);
        let mut saved = json!(data);
        saved["members"][0]["position"] = json!(explicit);
        let reopened = TeamState::decode(&serde_json::to_vec(&saved).unwrap()).unwrap();
        assert_eq!(reopened.members[0].position, expected);
    }
}

#[test]
fn v1_replay_stable_ids_protects_history_and_never_dispatches() {
    let first = TeamState::decode(V1).unwrap();
    let again = TeamState::decode(V1).unwrap();
    assert_eq!(json!(first), json!(again));
    assert_eq!(first.turns.len(), 7);
    assert_eq!(first.members[0].role, "主控，维护计划");
    assert!(first.members[0].position.is_empty());
    assert_eq!(first.members[0].style, "自然均衡");
    assert!(first.rooms[0].show_names);
    assert!(first.turns.iter().all(|t| t.legacy && !active(&t.status)));
    assert!(first.messages.iter().all(|m| m.receipts.is_empty()));
    assert_eq!(first.turns[3].status, "interrupted");
    assert!(first.turns[0].task_id.is_none() && first.turns[4].task_id.is_none());
    assert!(first.turns[1].task_id.is_some());
    assert_eq!(
        first.messages.iter().filter(|m| m.author.is_none()).count(),
        7
    );
    let original: serde_json::Value = serde_json::from_slice(V1).unwrap();
    let mut index = Vec::new();
    for (i, row) in first.turns.iter().enumerate() {
        let old = &original["turns"][i];
        let scope = first
            .messages
            .iter()
            .filter(|m| m.turn_id == row.id)
            .collect::<Vec<_>>();
        assert_eq!(old["id"], row.id);
        assert_eq!(scope[0].id, row.source_id);
        assert_eq!(old["text"], scope[0].body);
        assert_eq!(scope.len(), 1 + usize::from(!row.summary.is_empty()));
        assert!(
            scope
                .iter()
                .all(|m| m.legacy && m.target_ids.is_empty() && m.run_id.is_none())
        );
        assert_eq!(row.task_id.is_some(), matches!(i, 1 | 2 | 3 | 5 | 6));
        assert!(row.task_id.as_ref().is_none_or(|id| id == &row.id));
        for (j, job) in row.jobs.iter().enumerate() {
            assert_eq!(old["jobs"][j]["runIds"], json!(job.run_ids));
        }
        index.push(json!({
            "old": old["id"], "status": old["status"], "mode": row.mode,
            "turn": row.id, "source": row.source_id, "reply": scope.get(1).map(|m|&m.id),
            "task": row.task_id, "state": row.status, "quote": row.quote_id,
            "runs": row.jobs.iter().flat_map(|j|&j.run_ids).collect::<Vec<_>>(),
            "receipts": scope.iter().map(|m|m.receipts.len()).sum::<usize>()
        }));
    }
    eprintln!("TEAM_LEGACY_MAP {}", json!(index));
    let mut corrupted = json!(first);
    corrupted["messages"][0]["seq"] = json!(9);
    assert!(TeamState::decode(&serde_json::to_vec(&corrupted).unwrap()).is_err());
    let mut newer = json!(first);
    newer["schemaVersion"] = json!(3);
    assert!(TeamState::decode(&serde_json::to_vec(&newer).unwrap()).is_err());
}

#[test]
fn scoped_message_watermark_deduplicates_replay_and_pages_beyond_window() {
    let (mut state, send) = setup();
    let first = state.change(send.clone()).unwrap().unwrap();
    assert!(state.change(send.clone()).unwrap().is_none());
    let mut changed = send.clone();
    if let TeamAction::Send { text, .. } = &mut changed {
        *text = "another".into();
    }
    assert!(state.change(changed).is_err());
    for _ in 0..76 {
        let mut action = send.clone();
        if let TeamAction::Send { id, quote_id, .. } = &mut action {
            *id = uuid::Uuid::new_v4().to_string();
            *quote_id = Some(first.clone());
        }
        state.change(action).unwrap();
    }
    let mut q = TeamMessageQuery {
        room_id: state.rooms[0].id.clone(),
        generation: 0,
        through: None,
        after: 0,
        message_id: None,
    };
    let p = state.page(&q).unwrap();
    assert!(p.more);
    q.through = Some(p.through);
    q.after = p.messages.last().unwrap().seq;
    let mut other = send.clone();
    if let TeamAction::Send { id, .. } = &mut other {
        *id = uuid::Uuid::new_v4().to_string();
    }
    state.change(other).unwrap();
    let r = state.page(&q).unwrap();
    assert!(!r.more);
    assert_eq!(p.messages.len() + r.messages.len(), 77);
    q.through = None;
    q.after = 0;
    q.message_id = Some(first.clone());
    assert_eq!(state.page(&q).unwrap().messages.len(), 1);
    q.generation = 1;
    assert!(state.page(&q).is_err());
    let mut room = state.rooms[0].clone();
    room.id = id();
    room.version = 0;
    state
        .change(TeamAction::SaveRoom { room: room.clone() })
        .unwrap();
    q.room_id = room.id.clone();
    q.generation = 0;
    assert!(state.page(&q).is_err());
    assert!(state.validate_quote(&room, Some(&first), None).is_err());
}

#[test]
fn role_override_style_and_read_preferences_are_separate_snapshots() {
    let (mut state, send) = setup();
    let mut m = state.members[0].clone();
    m.position = "产品经理".into();
    m.style = "简短干练".into();
    state
        .change(TeamAction::SaveMember { member: m.clone() })
        .unwrap();
    let mut room = state.rooms[0].clone();
    room.roles.insert(m.id.clone(), "仅在此群检查交付".into());
    state
        .change(TeamAction::SaveRoom { room: room.clone() })
        .unwrap();
    assert!(state.change(TeamAction::SaveRoom { room }).is_err());
    let turn = state.change(send).unwrap().unwrap();
    m.style = "耐心细致".into();
    m.name = state.members[1].name.clone();
    state
        .change(TeamAction::SaveMember { member: m.clone() })
        .unwrap();
    let mut fresh = state.rooms[0].clone();
    fresh.show_names = false;
    state.change(TeamAction::SaveRoom { room: fresh }).unwrap();
    assert!(!state.rooms[0].show_names);
    assert_eq!(
        state.turn(&turn).unwrap().roster[0].role,
        "仅在此群检查交付"
    );
    let job = TeamJob {
        member_id: m.id.clone(),
        ..Default::default()
    };
    let mut before = state.turn(&turn).unwrap().clone();
    assert!(prompts::member(&before, &job).contains("先给结论"));
    assert_ne!(before.roster[0].name, m.name);
    before.roster[0] = m.clone();
    assert!(prompts::member(&before, &job).contains("解释依据"));
    m.style = "自定义".into();
    assert!(
        state
            .change(TeamAction::SaveMember { member: m.clone() })
            .is_err()
    );
    m.custom_style = "直接用法语".into();
    state
        .change(TeamAction::SaveMember { member: m.clone() })
        .unwrap();
    m.style = "无效风格".into();
    assert!(state.change(TeamAction::SaveMember { member: m }).is_err());
}

pub(super) fn post(s: &mut TeamState, text: &str) -> String {
    let key = id();
    s.change(TeamAction::Send {
        id: key.clone(),
        room_id: s.rooms[0].id.clone(),
        text: text.into(),
        mentions: vec![],
        materials: vec![],
        file_ids: vec![],
        generation: 0,
        quote_id: None,
        quote_file_id: None,
    })
    .unwrap();
    key
}
pub(super) fn plan_for(s: &TeamState) -> Value {
    let members = &s.rooms[0].member_ids;
    json!({"mode":"dispatch","title":"交付首页","reason":"先并行撰稿和设计，再做审核","leaderId":members[0],"jobs":[
        {"id":"copy","memberId":members[1],"goal":"整理首页文案","acceptance":"能阅读","proof":"text","dependsOn":[]},
        {"id":"ui","memberId":members[2],"goal":"首页用白色","acceptance":"有设计","proof":"text","dependsOn":[]},
        {"id":"review","memberId":members[0],"goal":"核实首页","acceptance":"给审阅结论","proof":"text","dependsOn":["copy","ui"]}
    ]})
}
#[test]
fn team_dispatch_refreshes_revoked_grants_without_expanding_saved_authority() {
    let (mut s, _) = setup();
    s.members[1].skill_ids = Some(vec!["activated".into(), "revoked".into()]);
    let member = s.members[1].id.clone();
    let source = post(&mut s, "整理首页");
    let mut proposal = plan_for(&s);
    proposal["jobs"][0]["memberId"] = json!(member);
    s.coordinate(&source, &proposal.to_string()).unwrap();
    let job = &mut s.turn_mut(&source).unwrap().jobs[0];
    job.status = "running".into();
    job.run_ids.push("queued".into());
    s.members[1].skill_ids = Some(vec!["activated".into(), "new".into()]);
    s.members[1].mcp_plugin_ids = Some(vec![]);
    s.members[1].read_only = true;
    let profile = s
        .dispatch_profile(&source, &member, "queued", Some(0))
        .unwrap();
    assert!(profile.read_only);
    assert_eq!(profile.skill_ids, Some(vec!["activated".to_string()]));
    assert_eq!(profile.mcp_plugin_ids, Some(vec![]));
    assert!(
        s.dispatch_profile(&source, &member, "stale", Some(0))
            .is_err()
    );
    let mut changed = s.rooms[0].clone();
    let leader = changed.leader_id.clone();
    changed.leader_id = member.clone();
    s.change(TeamAction::SaveRoom { room: changed }).unwrap();
    assert_eq!(s.turn(&source).unwrap().leader_id, leader);
    let next = post(&mut s, "新工作");
    assert_eq!(s.turn(&next).unwrap().leader_id, member);
    s.rooms[0].generation += 1;
    assert!(
        s.dispatch_profile(&source, &member, "queued", Some(0))
            .is_err()
    );
}

#[test]
fn team_excluded_speaker_is_rejected_even_when_missing_from_proposal_exclusions() {
    let (mut s, _) = setup();
    let source = post(&mut s, "不要让小满参与，其他人讨论一下");
    let member = s.members[1].id.clone();
    let bad = json!({"mode":"reply","memberIds":[member]});
    assert!(s.coordinate(&source, &bad.to_string()).is_err());
    let mut plan = plan_for(&s);
    plan["jobs"][0]["memberId"] = json!(member);
    assert!(s.coordinate(&source, &plan.to_string()).is_err());
    let all = json!({"mode":"discuss","reason":"全部邀请"});
    assert!(s.coordinate(&source, &all.to_string()).is_err());
}

#[test]
fn team_revision_inherits_unaffected_work_and_rejects_cyclic_or_stale_plans() {
    let (mut s, _) = setup();
    let first = post(&mut s, "设计首页");
    let mut plan = plan_for(&s);
    let mut invalid = plan.clone();
    invalid["jobs"][0]["dependsOn"] = json!(["review"]);
    assert!(s.coordinate(&first, &invalid.to_string()).is_err());
    assert!(s.turn(&first).unwrap().task_id.is_none());
    s.coordinate(&first, &plan.to_string()).unwrap();
    let t = s.turn_mut(&first).unwrap();
    t.status = "running".into();
    t.jobs[0].status = "running".into();
    t.jobs[0].run_ids.push("keep".into());
    t.jobs[1].status = "running".into();
    t.jobs[1].run_ids.push("revoke".into());
    let second = post(&mut s, "首页改蓝，另外整理清单");
    plan["taskId"] = json!(first);
    plan["baseVersion"] = json!(1);
    plan["jobs"][1]["goal"] = json!("首页用蓝色");
    let standalone = json!({"mode":"dispatch","title":"清单","reason":"单独交付","leaderId":s.rooms[0].leader_id,"jobs":[
        {"id":"list","memberId":s.members[1].id,"goal":"整理清单","acceptance":"有清单","proof":"text","dependsOn":[]}
    ]});
    let res = s
        .coordinate(
            &second,
            &json!({"mode":"bundle","actions":[plan,standalone]}).to_string(),
        )
        .unwrap();
    assert_eq!(res.revoke, ["revoke"]);
    assert_eq!(res.start.len(), 1);
    let t = s.turn(&second).unwrap();
    assert_eq!(t.plan_revision, 2);
    assert_eq!(t.task_id.as_ref(), Some(&first));
    assert_eq!(t.jobs[0].status, "inherited");
    assert_eq!(t.jobs[1].status, "queued");
    assert_eq!(t.jobs[2].status, "queued");
    assert_eq!(s.turn(&first).unwrap().jobs[1].status, "superseded");
    assert_eq!(s.messages[1].task_ids.len(), 2);
    assert_eq!(s.prior_attempts(t, &t.jobs[1], "new"), ["revoke"]);
    assert!(
        !s.prior_attempts(t, &t.jobs[0], "keep")
            .contains(&"revoke".to_string())
    );
    s.turn_mut(&second).unwrap().paused = true;
    assert!(s.effective_pause("keep"));
    assert!(!s.effective_pause("revoke"));
    s.turn_mut(&second).unwrap().paused = false;
    assert!(!s.effective_pause("keep"));
    assert!(
        s.change(TeamAction::Retry {
            turn_id: first.clone(),
            job_id: "review".into()
        })
        .is_err()
    );
    let target = s.turn_mut(&first).unwrap();
    target.jobs[0].status = "done".into();
    target.jobs[0].report = "文案".into();
    s.inherit_jobs(&second).unwrap();
    assert_eq!(s.turn(&second).unwrap().jobs[0].report, "文案");
    assert_eq!(s.turn(&second).unwrap().jobs[0].run_ids, ["keep"]);
    let third = post(&mut s, "按旧版本改颜色");
    assert!(s.coordinate(&third, &plan.to_string()).is_err());
    let control = |action: &str| {
        json!({"mode":"control","action":action,"taskId":first,"baseVersion":2}).to_string()
    };
    let pause = s.coordinate(&third, &control("pause")).unwrap();
    assert_eq!(pause.pauses, [(second.clone(), true)]);
    assert_eq!(s.turn(&second).unwrap().status, "pausing");
    let fourth = post(&mut s, "继续");
    assert_eq!(
        s.coordinate(&fourth, &control("resume")).unwrap().pauses,
        [(second.clone(), false)]
    );
    let cancel = post(&mut s, "停止");
    assert_eq!(
        s.coordinate(&cancel, &control("cancel")).unwrap().stop,
        [second.clone()]
    );
    assert_eq!(s.turn(&second).unwrap().status, "cancelling");
}
#[test]
fn team_decisions_use_verbatim_sources_reject_stale_or_sensitive_edits_and_do_not_revive() {
    let (mut s, _) = setup();
    let key = post(&mut s, "请记住配色由设计师确定");
    assert!(
        s.coordinate(&key, r#"{"mode":"remember","text":"用户喜欢黑色"}"#)
            .is_err()
    );
    s.coordinate(&key, r#"{"mode":"remember","text":"配色由设计师确定"}"#)
        .unwrap();
    let first = s.notes[0].clone();
    let mut edit = TeamNoteEdit {
        id: first.id,
        room_id: s.rooms[0].id.clone(),
        generation: 0,
        version: 1,
        text: "本次由产品经理定".into(),
        tag: "重要决策".into(),
        pinned: true,
        source_id: Some(key.clone()),
        delete: false,
    };
    s.revise_note(edit.clone()).unwrap();
    assert!(s.revise_note(edit.clone()).is_err());
    let follow = post(&mut s, "谁决定配色");
    assert!(
        s.turn(&follow)
            .unwrap()
            .history
            .join("")
            .contains("本次由产品经理定")
    );
    assert!(
        !s.turn(&follow)
            .unwrap()
            .history
            .join("")
            .contains("配色由设计师确定")
    );
    edit.version = 2;
    edit.delete = true;
    s.revise_note(edit).unwrap();
    s.refresh_context(&follow).unwrap();
    let ctx = s.turn(&follow).unwrap().history.join("");
    assert!(!ctx.contains("由产品经理定") && !ctx.contains("配色由设计师确定"));
    s.coordinate(&key, r#"{"mode":"remember","text":"配色由设计师确定"}"#)
        .unwrap();
    assert_eq!(s.notes.len(), 1);
    assert!(s.notes[0].deleted);
}
#[test]
fn team_spoken_replies_are_not_tasks_and_cannot_escalate_across_explicit_mentions() {
    let (mut s, send) = setup();
    let explicit = s.change(send).unwrap().unwrap();
    assert!(
        s.coordinate(
            &explicit,
            &json!({"mode":"reply","memberIds":[s.members[0].id]}).to_string()
        )
        .is_err()
    );
    let key = post(&mut s, "大家各说一个意见");
    s.coordinate(
        &key,
        r#"{"mode":"discuss","reason":"要求每人单独发表观点"}"#,
    )
    .unwrap();
    assert!(s.turn(&key).unwrap().task_id.is_none());
    assert!(s.messages[1].task_ids.is_empty());
    assert_eq!(s.messages[1].target_ids.len(), 3);
    let other = post(&mut s, "现在进度怎样");
    let duplicate = json!({"mode":"reply","memberIds":[s.members[1].id,s.members[1].id]});
    assert!(s.coordinate(&other, &duplicate.to_string()).is_err());
    let reply = json!({"mode":"reply","memberIds":[s.members[1].id]});
    s.coordinate(&other, &reply.to_string()).unwrap();
    assert!(s.turn(&other).unwrap().task_id.is_none());
    assert_eq!(s.messages[2].target_ids.len(), 1);
}

#[test]
fn team_notifications_obey_prefs_deduplicate_and_carry_only_authorized_ids() {
    use crate::tasks::{TaskCompletionTarget, TaskNotificationSettings};
    let (mut state, _) = setup();
    let key = post(&mut state, "一起看看");
    let prev = state.clone();
    let t = state.turn(&key).unwrap().clone();
    let member = t.roster[0].clone();
    state
        .append_reply(&t, &member, "谢谢认可", "one", &[])
        .unwrap();
    state
        .append_reply(&t, &member, "谢谢认可", "one", &[])
        .unwrap();
    assert_eq!(state.messages.len(), 2);
    assert!(state.new_notices(&prev).is_empty());
    state.rooms[0].notice = "全部消息".into();
    let items = state.new_notices(&prev);
    assert_eq!(items.len(), 1);
    assert!(state.new_notices(&state).is_empty());
    assert!(
        !serde_json::to_string(&items[0])
            .unwrap()
            .contains("谢谢认可")
    );
    let target = &items[0].target;
    let TaskCompletionTarget::Team {
        room_id,
        message_id,
        task_id,
        generation,
    } = target
    else {
        panic!("invalid target")
    };
    assert_eq!(room_id, &t.room_id);
    assert_eq!(message_id, &state.messages[1].id);
    assert!(task_id.is_none());
    assert_eq!(*generation, 0);
    assert!(
        !TaskNotificationSettings {
            agent: false,
            ..Default::default()
        }
        .enabled(target)
    );
    state.rooms[0].notice = "仅重要消息".into();
    let current = state.clone();
    state
        .append_reply(&t, &member, "@我，需确认首页版本", "two", &[])
        .unwrap();
    assert_eq!(state.new_notices(&current).len(), 1);
    assert!(state.decision_notice(&key, "q").is_some());
    state.rooms[0].notice = "免打扰".into();
    assert!(state.new_notices(&current).is_empty());
    assert!(state.decision_notice(&key, "q").is_none());
    assert!(state.messages[2].unread);
    state.rooms[0].generation += 1;
    state.rooms[0].notice = "全部消息".into();
    assert!(state.new_notices(&prev).is_empty());
}
#[test]
fn team_rejects_one_visible_mention_for_two_equally_named_participants() {
    let (mut state, mut send) = setup();
    state.members[1].name = "苏晚".into();
    state.members[2].name = "苏晚".into();
    state.members[1].position = "设计师".into();
    state.members[2].position = "设计师".into();
    if let TeamAction::Send { text, .. } = &mut send {
        *text = "@设计师·苏晚 请核实".into();
    }
    assert!(state.change(send.clone()).is_err());
    if let TeamAction::Send { text, .. } = &mut send {
        *text = "@设计师·苏晚 @设计师·苏晚 请核实".into();
    }
    assert!(state.change(send).unwrap().is_some());
    assert_eq!(state.messages[0].target_ids.len(), 2);
}

#[test]
fn team_review_requeues_only_directly_affected_steps_and_blocks_delegation_loops() {
    use super::cooperation::Request;
    let (mut s, _) = setup();
    let id = post(&mut s, "交付首页");
    s.coordinate(&id, &plan_for(&s).to_string()).unwrap();
    let turn = s.turn_mut(&id).unwrap();
    for j in &mut turn.jobs {
        j.report = format!("{} 已核对", j.id);
        j.status = "done".into();
        j.run_ids.push(format!("run:{}", j.id));
    }
    let ready = turn.clone();
    let issue = |t: &mut TeamTurn, i: usize, text: &str| {
        t.jobs[i].status = "failed".into();
        t.jobs[i].reply = text.to_owned();
    };
    issue(turn, 2, "日期布局在窄栏重叠");
    let mut other = turn.clone();
    assert!(
        other
            .collaborate(
                2,
                Request::Rework {
                    job_id: "review".into()
                }
            )
            .is_err()
    );
    turn.collaborate(
        2,
        Request::Rework {
            job_id: "ui".into(),
        },
    )
    .unwrap();
    assert_eq!(turn.jobs.len(), 3);
    assert_eq!(
        turn.jobs
            .iter()
            .map(|j| j.status.as_str())
            .collect::<Vec<_>>(),
        ["done", "queued", "queued"]
    );
    assert_eq!(turn.jobs[1].run_ids, ["run:ui"]);
    assert_eq!(turn.plan_revision, 2);
    assert!(prompts::member(turn, &turn.jobs[1]).contains("日期布局在窄栏重叠"));
    turn.jobs[1] = ready.jobs[1].clone();
    issue(turn, 2, "仍然存在同样的问题");
    turn.jobs[2].run_ids.push("review-2".into());
    assert!(
        turn.collaborate(
            2,
            Request::Rework {
                job_id: "ui".into()
            }
        )
        .is_err()
    );
    assert_eq!(turn.plan_revision, 2);
    let mut help = ready.clone();
    let helper = help.jobs[0].member_id.clone();
    issue(&mut help, 1, "请核实周一开始的日期格式");
    help.mentions = vec![help.jobs[1].member_id.clone()];
    assert!(
        help.collaborate(
            1,
            Request::Help {
                member_id: helper.clone()
            }
        )
        .is_err()
    );
    help.mentions.clear();
    help.collaborate(
        1,
        Request::Help {
            member_id: helper.clone(),
        },
    )
    .unwrap();
    assert!(help.is_support(&help.jobs[3]));
    assert_eq!(help.jobs[1].depends_on, [help.jobs[3].id.clone()]);
    assert!(prompts::member(&help, &help.jobs[3]).contains(r#""supportOnly":true"#));
    issue(&mut help, 3, "再请人核实");
    help.jobs[3].run_ids.push("help-1".into());
    assert!(
        help.collaborate(
            3,
            Request::Help {
                member_id: helper.clone()
            }
        )
        .is_err()
    );
    issue(&mut help, 1, "请核实周一开始的日期格式");
    help.jobs[1].run_ids.push("ui-2".into());
    assert!(
        help.collaborate(1, Request::Help { member_id: helper })
            .is_err()
    );
    assert_eq!(help.jobs.len(), 4);
}

#[test]
fn team_bundle_rejects_duplicate_work_with_another_reason_and_enforces_exclusions_on_help() {
    let (mut s, _) = setup();
    let first = post(&mut s, "陈默本次不参与，整理首页文案");
    let mut action = plan_for(&s);
    action["jobs"].as_array_mut().unwrap().truncate(1);
    let excluded = s.members[2].id.clone();
    action["excludedIds"] = json!([excluded]);
    let mut duplicate = action.clone();
    duplicate["reason"] = json!("另一个理由");
    duplicate["jobs"][0]["id"] = json!("renamed");
    let bundle = json!({"mode":"bundle","actions":[action,duplicate]});
    assert!(s.clone().coordinate(&first, &bundle.to_string()).is_err());
    s.coordinate(&first, &action.to_string()).unwrap();
    let t = s.turn_mut(&first).unwrap();
    assert_eq!(t.excluded_ids, [excluded.clone()]);
    t.jobs[0].status = "failed".into();
    t.jobs[0].run_ids.push(id());
    t.jobs[0].reply = "请帮忙找出标题".into();
    assert!(
        t.collaborate(
            0,
            super::cooperation::Request::Help {
                member_id: excluded
            }
        )
        .is_err()
    );
    assert!(t.exchanges.is_empty());
    assert_eq!(t.jobs.len(), 1);
}
