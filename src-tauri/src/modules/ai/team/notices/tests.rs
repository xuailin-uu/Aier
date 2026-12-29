use super::*;
use crate::modules::ai::team::tests::{plan_for, post, setup};

fn planned() -> (TeamState, String) {
    let (mut state, _) = setup();
    let id = post(&mut state, "交付首页");
    let proposal = plan_for(&state);
    state.coordinate(&id, &proposal.to_string()).unwrap();
    (state, id)
}

#[test]
fn team_notifications_match_explicit_mentions_between_punctuation_only() {
    let (mut state, _) = setup();
    let id = post(&mut state, "核实");
    let prior = state.clone();
    let t = state.turn(&id).unwrap().clone();
    let member = &t.roster[0];
    for (index, body) in [
        "请确认，@用户！",
        "（@我）请确认",
        "@用户？",
        "@我们",
        "@用户组",
        "abc@我",
        "普通回复",
    ]
    .iter()
    .enumerate()
    {
        state
            .append_reply(&t, member, body, &index.to_string(), &[])
            .unwrap();
    }
    let events = state.new_notices(&prior);
    assert_eq!(events.len(), 3);
    for (event, message) in events.iter().zip(&state.messages[1..=3]) {
        assert_eq!(event.task_id, format!("team-message:{}", message.id));
    }
    state.rooms[0].notice = "全部消息".into();
    assert_eq!(state.new_notices(&prior).len(), 7);
    state.rooms[0].notice = "免打扰".into();
    assert!(state.new_notices(&prior).is_empty());
    assert!(state.messages[1..].iter().all(|m| m.unread));
}

#[test]
fn team_notifications_ignore_empty_handoffs_duplicate_ids_and_unbound_targets() {
    let (mut state, id) = planned();
    state.rooms[0].notice = "全部消息".into();
    let prior = state.clone();
    let t = state.turn(&id).unwrap().clone();
    state
        .append_reply(&t, &t.roster[0], " \n", "internal", &[])
        .unwrap();
    assert!(state.new_notices(&prior).is_empty());
    state
        .append_reply(&t, &t.roster[0], "已交付", "public", &[])
        .unwrap();
    let message = state.messages.last().unwrap().clone();
    state.messages.push(message.clone());
    assert_eq!(state.new_notices(&prior).len(), 1);
    state.messages.pop();
    for invalid in [
        TeamMessage {
            room_id: "different".into(),
            ..message.clone()
        },
        TeamMessage {
            generation: 1,
            ..message.clone()
        },
        TeamMessage {
            legacy: true,
            ..message.clone()
        },
        TeamMessage {
            task_ids: vec![],
            ..message.clone()
        },
        TeamMessage {
            author: Some((&TeamMember::default()).into()),
            ..message.clone()
        },
    ] {
        *state.messages.last_mut().unwrap() = invalid;
        assert!(state.new_notices(&prior).is_empty());
    }
    state.messages.clear();
    assert!(state.decision_notice(&id, "approval").is_none());
}

#[test]
fn team_notifications_deduplicate_public_blocker_but_not_a_new_unreported_failure() {
    let (mut state, id) = planned();
    let prior = state.clone();
    let t = state.turn_mut(&id).unwrap();
    t.jobs[0].status = "failed".into();
    t.jobs[0].reply = "等待确认".into();
    t.jobs[0].run_ids.push("first".into());
    let t = t.clone();
    let author = t
        .roster
        .iter()
        .find(|member| member.id == t.jobs[0].member_id)
        .unwrap();
    state
        .append_reply(&t, author, "等待确认", "first", &[])
        .unwrap();
    let delivered = state.new_notices(&prior);
    assert_eq!(delivered.len(), 1);
    let active = state.clone();
    state.turn_mut(&id).unwrap().status = "failed".into();
    assert!(state.new_notices(&active).is_empty());

    let failed = state.clone();
    state
        .change(TeamAction::Retry {
            turn_id: id.clone(),
            job_id: "copy".into(),
        })
        .unwrap();
    assert!(state.new_notices(&failed).is_empty());
    let retry = state.clone();
    let t = state.turn_mut(&id).unwrap();
    t.jobs[0].run_ids.push("second".into());
    t.jobs[0].status = "failed".into();
    t.status = "failed".into();
    let blocked = state.new_notices(&retry);
    assert_eq!(blocked.len(), 1);
    assert_ne!(blocked[0].task_id, delivered[0].task_id);
    assert!(
        matches!(&blocked[0].target, TaskCompletionTarget::Team { message_id, task_id, .. }
        if message_id == &state.messages[0].id && task_id == &state.turns[0].task_id)
    );
    assert!(state.new_notices(&state).is_empty());
}

#[test]
fn team_notifications_only_alert_current_task_terminals_with_a_live_source() {
    let (state, id) = planned();
    for status in [
        "failed",
        "partial",
        "interrupted",
        "done",
        "cancelled",
        "paused",
        "running",
    ] {
        let mut next = state.clone();
        next.turn_mut(&id).unwrap().status = status.into();
        let important = matches!(status, "failed" | "partial" | "interrupted" | "done");
        assert_eq!(
            next.new_notices(&state).len(),
            usize::from(important),
            "{status}"
        );
        let mut revised = next.turn(&id).unwrap().clone();
        revised.id = "another".into();
        revised.plan_revision += 1;
        next.turns.push(revised);
        assert!(next.new_notices(&state).is_empty());
        next.turns.pop();
        next.messages[0].generation += 1;
        assert!(next.new_notices(&state).is_empty());
    }
}

#[test]
fn team_notifications_completion_after_public_delivery_does_not_repeat() {
    let (mut state, id) = planned();
    let prior = state.clone();
    let t = state.turn_mut(&id).unwrap();
    for job in &mut t.jobs {
        job.status = "done".into();
    }
    t.jobs[2].run_ids.push("reviewed".into());
    let t = t.clone();
    let author = t
        .roster
        .iter()
        .find(|member| member.id == t.jobs[2].member_id)
        .unwrap();
    state
        .append_reply(&t, author, "已交付", "reviewed", &[])
        .unwrap();
    assert_eq!(state.new_notices(&prior).len(), 1);
    let delivered = state.clone();
    state.turn_mut(&id).unwrap().status = "done".into();
    assert!(state.new_notices(&delivered).is_empty());
    assert_eq!(state.new_notices(&prior).len(), 1);
}

#[test]
fn team_notifications_settings_reopen_and_rejected_delivery_preserves_unread() {
    use crate::{
        infrastructure::task_notification_settings::NotificationSettingsFile,
        tasks::{
            TaskCompletionNavigation, TaskNotificationSettings, TaskRegistry, TrayDestination,
        },
    };
    use std::sync::Arc;

    let directory = tempfile::tempdir().unwrap();
    let settings = NotificationSettingsFile::open(directory.path());
    let registry = TaskRegistry::default();
    let clicks = Arc::new(TaskCompletionNavigation::default());
    let policy = settings.clone();
    let received = clicks.clone();
    registry.set_completion_sink(move |event| {
        if policy.enabled(&event.target) {
            received.activate(event).unwrap();
        }
    });
    let (mut state, _) = setup();
    let mut room = state.rooms[0].clone();
    room.notice = "全部消息".into();
    state.change(TeamAction::SaveRoom { room }).unwrap();
    let id = post(&mut state, "核对通知");
    let before = state.clone();
    let t = state.turn(&id).unwrap().clone();
    state
        .append_reply(&t, &t.roster[0], "公开回复", "first", &[])
        .unwrap();
    state.versioned();
    let denied = TaskNotificationSettings {
        agent: false,
        ..Default::default()
    };
    settings.save(denied).unwrap();
    assert_eq!(
        NotificationSettingsFile::open(directory.path())
            .get()
            .unwrap(),
        denied
    );
    let events = state.new_notices(&before);
    assert_eq!(events.len(), 1);
    registry.publish_completion(events[0].clone());
    assert!(clicks.next(None).is_none());
    let reopened = TeamState::decode(&serde_json::to_vec(&state).unwrap()).unwrap();
    assert_eq!(reopened.rooms[0].notice, "全部消息");
    assert_eq!(reopened.messages[1].body, "公开回复");
    assert!(reopened.messages[1].unread);
    settings.save(TaskNotificationSettings::default()).unwrap();
    assert!(reopened.new_notices(&state).is_empty());
    state
        .append_reply(&t, &t.roster[0], "另一条公开回复", "second", &[])
        .unwrap();
    let events = state.new_notices(&reopened);
    assert_eq!(events.len(), 1);
    registry.publish_completion(events[0].clone());
    clicks.activate(events[0].clone()).unwrap();
    let click = clicks.next(None).unwrap();
    assert_eq!(
        click.destination,
        TrayDestination::Completion {
            completion: events[0].clone()
        }
    );
    assert!(clicks.next(Some(&click.id)).is_none());
    assert!(registry.active_counts().is_empty());
    assert_eq!(registry.finished_count(), 0);
}
