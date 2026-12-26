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
fn setup() -> (TeamState, TeamAction) {
    let mut state = TeamState::default();
    for name in ["林夏", "小满", "陈默"] {
        state
            .change(TeamAction::SaveMember {
                member: TeamMember {
                    id: id(),
                    name: name.into(),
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
fn team_manual_accept_and_retry_preserve_prior_receipt_ids() {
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
    let accept = TeamAction::Accept {
        turn_id: id.clone(),
        job_id: "a".into(),
    };
    s.change(accept.clone()).unwrap();
    assert!(s.change(accept).is_err());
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
        let text = if messages.contains("你负责识别当前用户") {
            assert!(!messages.contains("仅限被点名成员"));
            assert!(body.get("tools").is_none());
            self.counts[0].fetch_add(1, Ordering::SeqCst);
            let jobs:Vec<_>=self.members.iter().enumerate().map(|(i,id)|json!({"id":format!("j{i}"),"memberId":id,"goal":"独立给出意见","acceptance":"提供观点","dependsOn":[],"proof":"text"})).collect();
            json!({"mode":"selected","reason":"用户点名","memberIds":self.members,"jobs":jobs})
        } else {
            assert!(messages.contains("仅限被点名成员"), "不是有效的成员请求");
            let index = if messages.contains("j0") { 0 } else { 1 };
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
        let first = json!({"id":"mock","object":"chat.completion.chunk","created":1,"model":"model-one","choices":[{"index":0,"delta":{"role":"assistant","content":text.to_string()},"finish_reason":null}]});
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
        if member.id == endpoint.members[1] {
            member.skill_ids = Some(vec![]);
            member.mcp_plugin_ids = Some(vec![]);
        }
        team.change(TeamAction::SaveMember { member })
            .await
            .unwrap();
    }
    team.change(TeamAction::SaveRoom {
        room: state.rooms[0].clone(),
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
    let restored = service();
    let snapshot = restored.snapshot(None).await.unwrap();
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
    restored.shutdown();
    restored.join().await;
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
fn team_history_does_not_leak_to_other_members_or_projects() {
    let (mut s, msg) = setup();
    s.change(msg).unwrap();
    let t = &mut s.turns[0];
    t.mode = "selected".into();
    t.status = "done".into();
    t.summary = "仅小满".into();
    t.jobs = vec![TeamJob {
        member_id: t.roster[1].id.clone(),
        ..Default::default()
    }];
    let mut next = t.clone();
    next.id = id();
    next.mentions.clear();
    assert!(s.history(&next).is_empty());
    next.mentions.push(next.roster[1].id.clone());
    assert_eq!(s.history(&next).len(), 1);
    next.project_id = Some(id());
    assert!(s.history(&next).is_empty());
}

#[test]
fn team_clarification_is_never_injected_into_a_later_group_message() {
    let (mut state, send) = setup();
    state.change(send).unwrap();
    let t = &mut state.turns[0];
    routing::apply_plan(t, r#"{"mode":"clarify","question":"需要哪份内部材料？"}"#).unwrap();
    let mut next = t.clone();
    next.id = id();
    next.mentions.clear();
    assert!(state.history(&next).is_empty());
}
