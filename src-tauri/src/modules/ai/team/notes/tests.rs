use super::*;
use serde_json::json;

fn id() -> String {
    uuid::Uuid::new_v4().to_string()
}

fn setup() -> TeamState {
    let mut data = TeamState::default();
    let member = TeamMember {
        id: id(),
        model_id: id(),
        name: "甲".into(),
        ..Default::default()
    };
    data.members.push(member.clone());
    for _ in 0..2 {
        data.rooms.push(TeamRoom {
            id: id(),
            project_id: Some("project".into()),
            leader_id: member.id.clone(),
            member_ids: vec![member.id.clone()],
            ..Default::default()
        });
    }
    data.versioned();
    data
}

fn send(s: &mut TeamState, room: usize, text: &str) -> String {
    let id = s
        .change(TeamAction::Send {
            id: id(),
            room_id: s.rooms[room].id.clone(),
            text: text.into(),
            mentions: vec![],
            materials: vec![],
            generation: 0,
            file_ids: vec![],
            quote_id: None,
            quote_file_id: None,
        })
        .unwrap()
        .unwrap();
    s.refresh_context(&id).unwrap();
    id
}

fn action(s: &TeamState, text: &str) -> TeamNoteEdit {
    let n = &s.notes[0];
    TeamNoteEdit {
        id: n.id.clone(),
        room_id: n.room_id.clone(),
        generation: n.generation,
        source_id: n.source_id.clone(),
        text: text.into(),
        version: n.history.last().unwrap().version,
        tag: "重要决策".into(),
        pinned: true,
        delete: false,
    }
}

fn remember(s: &mut TeamState, text: &str) -> String {
    let source = send(s, 0, &format!("请记住{text}"));
    s.coordinate(&source, &json!({"mode":"remember","text":text}).to_string())
        .unwrap();
    source
}

fn finish(s: &mut TeamState, key: &str, report: &str) -> TeamTurn {
    let t = s.turn_mut(key).unwrap();
    t.task_id = Some(key.into());
    t.status = "done".into();
    t.plan_revision = 1;
    t.title = "完成检查".into();
    t.jobs = vec![TeamJob {
        member_id: t.roster[0].id.clone(),
        status: "done".into(),
        goal: "核对资料".into(),
        report: report.into(),
        ..Default::default()
    }];
    t.clone()
}

#[test]
fn team_memory_blocks_bare_fragments_of_secrets_and_opted_out_sources() {
    for text in [
        "请记住我的密码是 DEMO_VALUE_123",
        "不要保存为记忆。核对 DEMO_VALUE_123",
    ] {
        let mut s = setup();
        let source = send(&mut s, 0, text);
        let raw = r#"{"mode":"remember","text":"DEMO_VALUE_123"}"#;
        assert!(s.coordinate(&source, raw).is_err());
        let task = finish(&mut s, &source, "DEMO_VALUE_123");
        s.remember_result(&task);
        assert!(s.notes.is_empty());
        assert!(
            !s.turn(&source)
                .unwrap()
                .note_error
                .as_deref()
                .unwrap_or_default()
                .contains("DEMO_VALUE_123")
        );
        let next = send(&mut s, 0, "接着上次做");
        assert!(!prompts::plan(s.turn(&next).unwrap()).contains("DEMO_VALUE_123"));
        assert_eq!(s.messages[0].body, text);
    }
}

#[test]
fn team_memory_conflict_suspends_both_sources_until_a_versioned_choice() {
    for chosen in ["首页用蓝色", "首页用红色"] {
        let mut s = setup();
        let original = remember(&mut s, "首页用蓝色");
        s.revise_note(action(&s, "首页用蓝色")).unwrap();
        let incoming = send(&mut s, 0, "请改为首页用红色");
        let conflict = json!({"mode":"remember","text":"首页用红色",
            "conflictWith":{"id":s.notes[0].id,"version":2}})
        .to_string();
        let consumed = format!("note:{}:2", s.notes[0].id);
        s.turn_mut(&incoming)
            .unwrap()
            .consumed_notes
            .push(consumed.clone());
        s.turn_mut(&incoming).unwrap().history.clear();
        s.coordinate(&incoming, &conflict).unwrap();
        assert!(
            !s.turn(&incoming)
                .unwrap()
                .consumed_notes
                .contains(&consumed)
        );
        assert_eq!(s.notes.len(), 1);
        assert_eq!(s.notes[0].history[1].source_id.as_ref(), Some(&original));
        let proposal = &s.notes[0].history[2];
        assert_eq!(proposal.conflict_with, Some(2));
        assert_eq!(proposal.source_id.as_ref(), Some(&incoming));
        let wait = send(&mut s, 0, "当前设计决定是什么？");
        let before = prompts::plan(s.turn(&wait).unwrap());
        assert!(!before.contains("首页用红色") && !before.contains("首页用蓝色"));
        assert!(s.revise_note(action(&s, "任意写入")).is_err());
        let choice = action(&s, chosen);
        s.revise_note(choice.clone()).unwrap();
        assert!(s.revise_note(choice).is_err());
        let saved = &s.notes[0];
        let latest = saved.history.last().unwrap();
        assert_eq!(latest.version, 4);
        assert!(latest.pinned && latest.conflict_with.is_none());
        assert_eq!(
            saved.source_id.as_ref(),
            Some(if chosen == "首页用蓝色" {
                &original
            } else {
                &incoming
            })
        );
        let mut recovered = TeamState::decode(&serde_json::to_vec(&s).unwrap()).unwrap();
        recovered.refresh_context(&wait).unwrap();
        let prompt = prompts::plan(recovered.turn(&wait).unwrap());
        assert!(prompt.contains(chosen));
        assert!(!prompt.contains(if chosen == "首页用蓝色" {
            "首页用红色"
        } else {
            "首页用蓝色"
        }));
        recovered.coordinate(&incoming, &conflict).unwrap();
        assert_eq!(recovered.notes[0].history.len(), 4);
        let mut delete = action(&recovered, chosen);
        delete.delete = true;
        recovered.revise_note(delete).unwrap();
        recovered
            .coordinate(&original, r#"{"mode":"remember","text":"首页用蓝色"}"#)
            .unwrap();
        recovered.coordinate(&incoming, &conflict).unwrap();
        assert_eq!(recovered.notes.len(), 1);
        assert!(recovered.notes[0].history.is_empty());
        let after = send(&mut recovered, 0, "下一步怎么做");
        let prompt = prompts::plan(recovered.turn(&after).unwrap());
        assert!(!prompt.contains("首页用红色") && !prompt.contains("首页用蓝色"));
    }
}

#[test]
fn team_memory_rechecks_room_snapshot_visibility_and_stale_versions() {
    let mut s = setup();
    let earlier = send(&mut s, 0, "请记住首页用红色");
    remember(&mut s, "首页用蓝色");
    let other = send(&mut s, 1, "请记住首页用红色");
    let conflict = json!({"mode":"remember","text":"首页用红色",
        "conflictWith":{"id":s.notes[0].id,"version":1}})
    .to_string();
    assert!(!prompts::plan(s.turn(&other).unwrap()).contains("首页用蓝色"));
    assert!(s.coordinate(&earlier, &conflict).is_err());
    assert!(s.coordinate(&other, &conflict).is_err());
    let stale = send(&mut s, 0, "请改为首页用红色");
    s.revise_note(action(&s, "首页用绿色")).unwrap();
    assert!(s.coordinate(&stale, &conflict).is_err());
    let unrelated = remember(&mut s, "文档用中文");
    assert_eq!(s.notes.len(), 2);
    assert_eq!(s.notes[0].history.last().unwrap().text, "首页用绿色");
    let revoked = send(&mut s, 0, "请记住文档用英文");
    s.rooms[0].project_id = Some("other".into());
    assert!(
        s.coordinate(&revoked, r#"{"mode":"remember","text":"文档用英文"}"#)
            .is_err()
    );
    assert_eq!(s.notes[1].source_id.as_ref(), Some(&unrelated));
}

#[test]
fn team_memory_clears_derived_context_and_preserves_raw_chat_and_other_rooms() {
    let mut s = setup();
    let original = remember(&mut s, "蓝色标记_OLD");
    let actor = send(&mut s, 0, "目前配色？");
    let t = s.turn(&actor).unwrap().clone();
    s.append_reply(&t, &t.roster[0], "现有约定是蓝色标记_OLD", "answer", &[])
        .unwrap();
    let follow = send(&mut s, 0, "继续");
    let other = send(&mut s, 1, "其他项目");
    s.turn_mut(&other)
        .unwrap()
        .history
        .push("其他群缓存".into());
    assert!(
        s.turn(&follow)
            .unwrap()
            .history
            .join("")
            .contains("蓝色标记_OLD")
    );
    s.revise_note(action(&s, "红色标记_NEW")).unwrap();
    assert!(
        s.turns
            .iter()
            .filter(|t| t.room_id == s.rooms[0].id)
            .all(|t| !t.history.join("").contains("蓝色标记_OLD"))
    );
    assert!(
        s.turn(&other)
            .unwrap()
            .history
            .join("")
            .contains("其他群缓存")
    );
    s.refresh_context(&follow).unwrap();
    let fresh = prompts::plan(s.turn(&follow).unwrap());
    assert!(fresh.contains("红色标记_NEW") && !fresh.contains("蓝色标记_OLD"));
    s.revise_note(action(&s, "蓝色标记_OLD")).unwrap();
    assert_eq!(s.notes[0].history.last().unwrap().version, 3);
    let mut delete = action(&s, "蓝色标记_OLD");
    delete.delete = true;
    s.revise_note(delete).unwrap();
    s.refresh_context(&follow).unwrap();
    let prompt = prompts::plan(s.turn(&follow).unwrap());
    assert!(!prompt.contains("红色标记_NEW") && !prompt.contains("蓝色标记_OLD"));
    assert_eq!(
        s.messages.iter().find(|m| m.id == original).unwrap().body,
        "请记住蓝色标记_OLD"
    );
    assert!(!serde_json::to_string(&s.notes).unwrap().contains("标记_"));
}

#[test]
fn team_memory_rejects_late_summaries_and_replayed_terminal_events_after_deletion() {
    let mut s = setup();
    let key = send(&mut s, 0, "检查资料");
    let task = finish(&mut s, &key, "原结论");
    s.remember_result(&task);
    s.remember_result(&task);
    assert_eq!(s.notes[0].history.len(), 1);
    let mut delete = action(&s, "");
    delete.delete = true;
    s.revise_note(delete).unwrap();
    s.remember_result(&task);
    let mut recovered = TeamState::decode(&serde_json::to_vec(&s).unwrap()).unwrap();
    recovered.remember_result(&task);
    assert!(recovered.notes[0].deleted && recovered.notes[0].history.is_empty());
    let next = send(&mut recovered, 0, "继续工作");
    let data = recovered.turn(&next).unwrap();
    assert!(!prompts::plan(data).contains("原结论"));
    assert!(!data.context_refs.contains(&key));
}

#[test]
fn team_memory_legacy_archive_removes_only_proven_derived_content() {
    let mut s = setup();
    let key = remember(&mut s, "DEMO_VALUE_123");
    let mut corrected = action(&s, "保留人工纠正");
    corrected.pinned = false;
    s.revise_note(corrected).unwrap();
    let mut standalone = action(&s, "保留独立手写");
    standalone.id = id();
    standalone.version = 0;
    standalone.source_id = None;
    s.revise_note(standalone).unwrap();
    let source = "请记住我的密码是 DEMO_VALUE_123";
    s.turn_mut(&key).unwrap().text = source.into();
    s.messages[0].body = source.into();
    s.notes[0].history[0].source_id = None;
    let mut legacy = s.notes[0].clone();
    legacy.id = id();
    legacy.history.truncate(1);
    legacy.retired_sources.clear();
    s.notes.push(legacy);
    s.sanitize_note_sources();
    let once = serde_json::to_vec(&s.notes).unwrap();
    s.sanitize_note_sources();
    assert_eq!(serde_json::to_vec(&s.notes).unwrap(), once);
    assert!(
        !serde_json::to_string(&s.notes)
            .unwrap()
            .contains("DEMO_VALUE_123")
    );
    assert_eq!(s.notes[0].history.len(), 1);
    assert_eq!(s.notes[0].history[0].text, "保留人工纠正");
    assert_eq!(s.notes[1].history[0].text, "保留独立手写");
    assert!(s.notes[2].deleted);
    assert_eq!(s.messages[0].body, source);
    let fresh = send(&mut s, 0, "继续");
    let prompt = prompts::plan(s.turn(&fresh).unwrap());
    assert!(prompt.contains("保留人工纠正") && prompt.contains("保留独立手写"));
    assert!(!prompt.contains("DEMO_VALUE_123"));
}

#[test]
fn team_memory_stale_terminal_projection_cannot_replace_current_evidence() {
    let mut s = setup();
    let key = send(&mut s, 0, "检查资料");
    let mut obsolete = finish(&mut s, &key, "当前有效结果");
    obsolete.jobs[0].report = "已撤回旧结论".into();
    s.remember_result(&obsolete);
    assert!(s.notes[0].history[0].text.contains("当前有效结果"));
    assert!(!s.notes[0].history[0].text.contains("已撤回旧结论"));
    let mut event = obsolete;
    event.plan_revision += 1;
    s.remember_result(&event);
    assert_eq!(s.notes[0].history.len(), 1);
}

#[test]
fn team_memory_only_dispatched_consumers_invalidate_delayed_summaries() {
    let mut s = setup();
    remember(&mut s, "旧约定_A22");
    let queued = send(&mut s, 0, "正在等槽位");
    let running = send(&mut s, 0, "正在执行");
    let reference = format!("note:{}:1", s.notes[0].id);
    for key in [&queued, &running] {
        let t = s.turn_mut(key).unwrap();
        assert!(t.context_refs.contains(&reference));
        t.request_ids.push(id());
        t.history.clear();
    }
    let dispatched = s.turn_mut(&running).unwrap();
    dispatched
        .consumed_notes
        .extend([reference.clone(), "note:other:9".into()]);
    s.revise_note(action(&s, "更新后的约定_A22")).unwrap();
    for key in [&queued, &running] {
        let t = s.turn(key).unwrap();
        assert!(!t.context_refs.contains(&reference));
        assert!(!t.consumed_notes.contains(&reference));
    }
    assert_eq!(s.turn(&running).unwrap().consumed_notes, ["note:other:9"]);
    s.refresh_context(&queued).unwrap();
    assert!(prompts::plan(s.turn(&queued).unwrap()).contains("更新后的约定_A22"));
    let delayed = finish(&mut s, &running, "旧约定_A22 的迟到结论");
    s.remember_result(&delayed);
    let valid = finish(&mut s, &queued, "新请求的结果");
    s.remember_result(&valid);
    assert!(
        s.notes
            .iter()
            .any(|note| note.task_id.as_ref() == Some(&queued))
    );
    assert!(
        !s.notes
            .iter()
            .any(|note| note.task_id.as_ref() == Some(&running))
    );
    let next = send(&mut s, 0, "继续");
    let prompt = prompts::plan(s.turn(&next).unwrap());
    assert!(prompt.contains("新请求的结果") && !prompt.contains("旧约定_A22"));
}

#[test]
fn team_memory_restoring_manual_decision_never_invents_a_chat_source() {
    let mut s = setup();
    let manual = TeamNoteEdit {
        id: id(),
        room_id: s.rooms[0].id.clone(),
        generation: 0,
        version: 0,
        text: "使用离线资料".into(),
        tag: "重要决策".into(),
        pinned: true,
        source_id: None,
        delete: false,
    };
    s.revise_note(manual).unwrap();
    let message = send(&mut s, 0, "改为使用在线资料");
    let proposal = json!({"mode":"remember","text":"使用在线资料","conflictWith":{"id":s.notes[0].id,"version":1}});
    s.coordinate(&message, &proposal.to_string()).unwrap();
    s.revise_note(action(&s, "使用在线资料")).unwrap();
    assert_eq!(s.notes[0].source_id.as_deref(), Some(message.as_str()));
    s.revise_note(action(&s, "使用离线资料")).unwrap();
    assert!(s.notes[0].source_id.is_none());
    assert!(s.notes[0].history.last().unwrap().source_id.is_none());
}
