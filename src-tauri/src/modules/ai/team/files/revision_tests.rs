use super::*;
use crate::{
    infrastructure::{
        ai_team_repository::TeamRepository, protection::TestDataProtector,
        web_search_repository::WebSearchRepository,
    },
    modules::ai::{
        agent::{AgentToolCall, AgentToolStatus},
        sandbox::mutation_key,
        team::{
            FileStore, TeamFileAction, TeamFileRequest, TeamIdentity, TeamJob, TeamMember,
            TeamMessage, TeamRoom, TeamService, TeamState, TeamTurn,
        },
    },
};
use base64::engine::general_purpose::STANDARD;
use serde_json::json;
use sha2::{Digest, Sha256};
use uuid::Uuid;

const PATH: &str = "/project/server.py";
const OLD: &[u8] = b"print('initial')";
const NEW: &[u8] = b"print('ready')\n";

fn id() -> String {
    Uuid::new_v4().to_string()
}

#[derive(Deserialize)]
struct Publication {
    report: String,
    calls: Vec<AgentToolCall>,
    records: Vec<(String, String, String)>,
}

fn example(before: Option<&[u8]>, after: &[u8]) -> Publication {
    let mut files = json!({"/project/local.txt":STANDARD.encode(b"user input")});
    if let Some(bytes) = before {
        files[PATH] = json!(STANDARD.encode(bytes));
    }
    let mut delta = json!({(PATH):STANDARD.encode(after)});
    if before.is_some() {
        delta["/project/local.txt"] = json!(STANDARD.encode(b"private edit"));
    }
    let records = [
        (
            "sandbox-origin".to_owned(),
            "sandbox.origin",
            json!({"files":files,"partial":false}),
        ),
        (
            mutation_key("write"),
            "sandbox.change",
            json!({"result":null,"delta":delta}),
        ),
    ]
    .into_iter()
    .map(|(id, name, data)| (id, name.to_owned(), data.to_string()))
    .collect();
    let mut edit = AgentToolCall::activity("edit_file", AgentToolStatus::Completed);
    edit.id = "write".into();
    edit.change_summary = Some(Default::default());
    let mut publish = AgentToolCall::activity("project_edit", AgentToolStatus::Completed);
    publish.id = "verify".into();
    publish.started_at_ms = Some(if before.is_some() { 200 } else { 100 });
    publish.duration_ms = Some(10);
    publish.arguments = json!({"action":"verify","command":"check"}).to_string();
    let mut output = json!({"status":"written_and_verified","exitCode":0,
        "operations":[{"operation":if before.is_some() {"modify"} else {"create"},"path":PATH}],
        "readback":{(PATH):format!("{:x}",Sha256::digest(after))}});
    if before.is_some() {
        output["operations"]
            .as_array_mut()
            .unwrap()
            .push(json!({"operation":"modify","path":"/project/local.txt"}));
        output["readback"]["/project/local.txt"] =
            json!(format!("{:x}", Sha256::digest(b"private edit")));
    }
    publish.output = Some(output.to_string());
    let report = "已交付 `/project/server.py`，另有 `/project/local.txt`";
    Publication {
        report: report.to_owned(),
        calls: vec![edit, publish],
        records,
    }
}

async fn publication(
    chat: &AiChatService,
    project: &str,
    model: &str,
    member: &TeamMember,
    input: Publication,
) -> TeamJob {
    let host = chat.team_host().await.unwrap();
    let pool = host.pool().unwrap();
    let run = id();
    AiScopeRepository(pool)
        .create_team_run(chat.pool().unwrap(), &run, model, Some(project), true)
        .await
        .unwrap();
    let (user, reply) = host
        .create_generation_messages(&agent_tests::request(&run, "交付程序"), &[])
        .await
        .unwrap();
    let journal = AgentJournal::new(pool, &run, &id());
    let options = serde_json::from_value(json!({
        "model":model,"group":project,"plugins":[],"selections":[]
    }))
    .unwrap();
    journal.start(&user.id, &reply.id, &options).await.unwrap();
    for (key, name, receipt) in input.records {
        journal
            .begin_operation(&key, &name, &json!({}))
            .await
            .unwrap();
        journal
            .finish_operation(&key, &receipt, false)
            .await
            .unwrap();
    }
    let report = input.report.as_str();
    journal
        .persist_tools(json!(input.calls).to_string(), report)
        .await
        .unwrap();
    host.finish_assistant(&reply.id, report, "completed")
        .await
        .unwrap();
    TeamJob {
        id: id(),
        status: "done".into(),
        member_id: member.id.clone(),
        run_ids: vec![run],
        report: report.into(),
        proof: "command".into(),
        ..Default::default()
    }
}

#[tokio::test]
async fn team_file_reopens_indexed_edits_and_downloads_the_verified_version_once() {
    verify(vec![example(None, OLD), example(Some(OLD), NEW)], None).await;
}

#[tokio::test]
#[ignore = "requires isolated project journal receipts in AI_TEAM_FILE_REVISIONS"]
async fn team_file_replay_cross_member_publications() {
    let path = PathBuf::from(std::env::var_os("AI_TEAM_FILE_REVISIONS").unwrap());
    let input = serde_json::from_slice(&std::fs::read(&path).unwrap()).unwrap();
    verify(input, Some(path.with_extension("downloads"))).await;
}

async fn verify(input: Vec<Publication>, export: Option<PathBuf>) {
    let (root, chat, ai, model, _) = agent_tests::fixture("http://127.0.0.1:1/v1").await;
    let folder = tempfile::tempdir_in(root.path()).unwrap();
    let project = id();
    let selection = projects::Selection::open_project(folder.path()).unwrap();
    AiScopeRepository(chat.pool().unwrap())
        .save_project(
            &project,
            "临时项目",
            Some(&selection.path),
            Some(&selection.identity),
            None,
            false,
        )
        .await
        .unwrap();
    drop(selection);
    std::fs::write(folder.path().join("server.py"), b"unrelated live edit").unwrap();
    let db = Persistence::for_test(
        &root.path().join("team.sqlite"),
        Arc::new(TestDataProtector),
    )
    .await;
    let slots = Arc::new(Semaphore::new(4));
    let service = || {
        TeamService::new(
            &db,
            slots.clone(),
            TaskRegistry::default(),
            chat.clone(),
            ai.clone(),
            Arc::new(WebSearchService::new(WebSearchRepository::from_persistence(&db)).unwrap()),
        )
    };
    let repo = TeamRepository::new(&db, slots.clone());
    let roster = (0..input.len())
        .map(|index| TeamMember {
            id: id(),
            name: format!("成员{index}"),
            ..Default::default()
        })
        .collect::<Vec<_>>();
    let room = TeamRoom {
        id: id(),
        project_id: Some(project.clone()),
        member_ids: roster.iter().map(|m| m.id.clone()).collect(),
        ..Default::default()
    };
    let mut jobs = Vec::new();
    for (member, input) in roster.iter().zip(input) {
        jobs.push(publication(&chat, &project, &model.id, member, input).await);
    }
    let second = if export.is_none() { jobs.pop() } else { None };
    let turn = TeamTurn {
        id: id(),
        source_id: id(),
        task_id: Some(id()),
        room_id: room.id.clone(),
        project_id: room.project_id.clone(),
        status: "partial".into(),
        mode: "dispatch".into(),
        roster: roster.to_vec(),
        jobs,
        ..Default::default()
    };
    let source = TeamMessage {
        id: turn.source_id.clone(),
        room_id: room.id.clone(),
        turn_id: turn.id.clone(),
        seq: 1,
        ..Default::default()
    };
    let summary = TeamMessage {
        id: id(),
        seq: 2,
        author: Some(TeamIdentity {
            id: "host:delivery".into(),
            name: "交付汇总".into(),
            position: "工具箱".into(),
            avatar: String::new(),
        }),
        ..source.clone()
    };
    let state = TeamState {
        rooms: vec![room.clone()],
        members: roster.to_vec(),
        turns: vec![turn],
        messages: vec![source, summary.clone()],
        revision: 1,
        ..Default::default()
    };
    repo.write(&state, 0).await.unwrap();
    if let Some(export) = export {
        let host = service();
        let result = host.snapshot(None).await.unwrap();
        let delivery = &result.messages[1];
        assert_eq!(delivery.id, summary.id);
        assert_eq!(delivery.file_ids.len(), 11, "{}", delivery.body);
        let store = FileStore::new(&chat, slots.clone());
        std::fs::create_dir(&export).unwrap();
        for id in &delivery.file_ids {
            let file = result.files.iter().find(|file| file.id == *id).unwrap();
            let relative = file.relative_path.strip_prefix("project/").unwrap();
            crate::modules::ai::task_shell::validate_path(relative).unwrap();
            let target = export.join(relative);
            assert!(!target.exists());
            std::fs::create_dir_all(target.parent().unwrap()).unwrap();
            let staged = store
                .stage_download(file, target.clone(), CancellationToken::new())
                .await
                .unwrap();
            store.publish_download(staged, target).await.unwrap();
            println!("{} v{} {}", relative, file.version, file.sha256);
        }
        host.shutdown();
        host.join().await;
        let reopened = service();
        let same = reopened.snapshot(None).await.unwrap();
        assert_eq!(same.revision, result.revision);
        assert_eq!(same.messages[1].file_ids, delivery.file_ids);
        reopened.shutdown();
        reopened.join().await;
        chat.shutdown();
        chat.wait_for_shutdown().await;
        return;
    }
    let second = second.unwrap();
    let initial = service();
    let mut old = initial.snapshot(None).await.unwrap();
    initial.shutdown();
    initial.join().await;
    assert_eq!(old.files.len(), 1);
    let original = old.files[0].clone();
    old.messages.push(TeamMessage {
        id: id(),
        seq: 3,
        author: Some((&roster[0]).into()),
        ..old.messages[1].clone()
    });
    old.messages[1].file_ids.clear();
    old.turns[0]
        .indexed_artifact_runs
        .extend(second.run_ids.clone());
    old.turns[0].jobs.insert(0, second);
    let revision = old.revision;
    old.revision += 1;
    repo.write(&old, revision).await.unwrap();
    let restored = service();
    let updated = restored.snapshot(None).await.unwrap();
    assert_eq!(
        updated.files.len(),
        2,
        "only the delivered program has a new version"
    );
    let latest = &updated.files[1];
    assert_eq!(latest.version, 2);
    assert_eq!(latest.sha256, format!("{:x}", Sha256::digest(NEW)));
    assert_eq!(updated.messages[1].id, summary.id);
    assert_eq!(updated.messages[1].file_ids, [latest.id.clone()]);
    assert_eq!(updated.messages[2].file_ids, [original.id.clone()]);
    assert!(!updated.messages[1].unread);
    let store = FileStore::new(&chat, slots.clone());
    for (file, expected) in [(&original, OLD), (latest, NEW)] {
        let target = root.path().join(format!("export-{}.py", file.version));
        let staged = store
            .stage_download(file, target.clone(), CancellationToken::new())
            .await
            .unwrap();
        store
            .publish_download(staged, target.clone())
            .await
            .unwrap();
        assert_eq!(std::fs::read(target).unwrap(), expected);
    }
    restored.shutdown();
    restored.join().await;
    let reopened = service();
    let same = reopened.snapshot(None).await.unwrap();
    assert_eq!(same.revision, updated.revision);
    assert_eq!(same.messages[1].file_ids, updated.messages[1].file_ids);
    reopened
        .file(TeamFileRequest {
            room_id: room.id.clone(),
            generation: room.generation,
            action: TeamFileAction::Remove {
                file_id: latest.id.clone(),
            },
        })
        .await
        .unwrap();
    reopened.shutdown();
    reopened.join().await;
    let removed = service();
    assert_eq!(removed.snapshot(None).await.unwrap().files.len(), 1);
    removed.shutdown();
    removed.join().await;
    chat.shutdown();
    chat.wait_for_shutdown().await;
}
