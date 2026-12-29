use super::*;

pub(super) async fn after_revision(r: &mut RoomRun, first: &str, second: &str) {
    let state = r.team.snapshot(None).await.unwrap();
    let list = state
        .turns
        .iter()
        .find(|t| t.source_id == second && t.id != second)
        .unwrap();
    assert_eq!(terminal(&r.team, &list.id).await.status, "done");
    let quote = state
        .messages
        .iter()
        .find(|m| m.body == "蓝色首页和文案已核实。")
        .unwrap()
        .id
        .clone();
    let kept = state.turn(second).unwrap().jobs[0].run_ids.clone();
    let original = "发布安排在周二";
    let current = "发布改到周四";
    let decision = r.send("请记住发布安排在周二", vec![], None).await;
    r.plan(&decision)
        .await
        .send(json!({"mode":"remember","text":original}));
    let saved = terminal(&r.team, &decision).await;
    assert_eq!(saved.status, "done");
    assert!(saved.task_id.is_none());
    let notes = r.team.snapshot(None).await.unwrap().notes;
    let note = notes
        .iter()
        .find(|n| n.source_id.as_deref() == Some(decision.as_str()))
        .unwrap();
    let mut edit = TeamNoteEdit {
        id: note.id.clone(),
        room_id: r.room.id.clone(),
        generation: r.room.generation,
        version: 1,
        text: current.into(),
        tag: "重要决策".into(),
        pinned: true,
        source_id: Some(decision.clone()),
        delete: false,
    };
    r.team
        .change(TeamAction::Note { edit: edit.clone() })
        .await
        .unwrap();
    r.reopen_tomorrow().await;
    let member = r.room.member_ids[1].clone();
    let follow = r
        .send(
            "按昨天的结论，现在首页用的什么颜色？",
            vec![member.clone()],
            Some(quote.clone()),
        )
        .await;
    let check = |history: &Value| {
        let body = history.to_string();
        for required in [current, first, quote.as_str(), "首页用蓝色", "清单"] {
            assert!(body.contains(required), "missing {required}");
        }
        for stale in [original, "已经废弃的白色", "隔离群乙的标记"] {
            assert!(!body.contains(stale), "unexpected {stale}");
        }
    };
    let routing = r.plan(&follow).await;
    check(&routing.data["publicHistory"]);
    routing.send(json!({"mode":"reply","memberIds":[member]}));
    let speaker = r.next().await;
    assert_eq!(speaker.data["myMemberId"], member);
    check(&speaker.data["history"]);
    assert!(!speaker.has_tools);
    speaker.send(json!("用的是蓝色，文案也核过了。"));
    assert!(terminal(&r.team, &follow).await.task_id.is_none());
    edit.version = 2;
    edit.delete = true;
    r.team
        .change(TeamAction::Note { edit: edit.clone() })
        .await
        .unwrap();
    edit.delete = false;
    assert!(r.team.change(TeamAction::Note { edit }).await.is_err());
    let praise = r.send("干的不错", vec![], None).await;
    let reply = r.plan(&praise).await;
    let cleared = |data: &Value| {
        let text = data.to_string();
        assert!(!text.contains(original) && !text.contains(current));
    };
    cleared(&reply.data);
    reply.send(json!({"mode":"reply","memberIds":[member]}));
    let thanks = r.next().await;
    cleared(&thanks.data);
    thanks.send(json!("谢谢夸奖！"));
    assert!(terminal(&r.team, &praise).await.task_id.is_none());
    let end = r.team.snapshot(None).await.unwrap();
    assert_eq!(end.messages.last().unwrap().body, "谢谢夸奖！");
    assert_eq!(
        end.turns
            .iter()
            .filter_map(|t| t.task_id.as_ref())
            .collect::<HashSet<_>>()
            .len(),
        2
    );
    assert_eq!(end.turn(second).unwrap().jobs[0].run_ids, kept);
    let receipts = |key: &str| {
        let msg = end.messages.iter().find(|m| m.id == key).unwrap();
        assert_eq!(msg.target_ids, [member.clone()]);
        assert_eq!(msg.receipts.len(), 1);
        assert_eq!(msg.receipts[0].member_id, member);
        msg.receipts[0].request_id.clone()
    };
    eprintln!(
        "TEAM_NEXT_DAY {}",
        json!({
            "original":first, "revised":second, "retainedRun":kept, "list":list.task_id,
            "source":quote,"decision":decision,"note":note.id,"member":member,
            "question":follow,"read":receipts(&follow),"praise":praise,"praiseRead":receipts(&praise),
            "tasks":2,
        })
    );
}
