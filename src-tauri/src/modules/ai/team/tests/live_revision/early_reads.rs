use super::*;

async fn streaming_member(work: bool) {
    let mut room = RoomRun::new().await;
    let member = room.room.leader_id.clone();
    let text = if work {
        "撰写一份首页简介"
    } else {
        "Rust开发怎么样"
    };
    let source = room.send(text, vec![], None).await;
    let plan = if work {
        json!({"mode":"dispatch","leaderId":member,"title":"首页简介","reason":"单独交付","jobs":[
            {"id":"intro","memberId":member,"goal":text,"acceptance":"可用的首页简介","proof":"text","dependsOn":[]}
        ]})
    } else {
        json!({"mode":"reply","memberIds":[member]})
    };
    room.plan(&source).await.send(plan);
    let frame = room.next().await;
    assert_eq!(frame.data["teamSourceId"], source);
    assert_eq!(frame.data["request"], text);
    let before = room.team.snapshot(None).await.unwrap();
    assert!(before.messages[0].receipts.is_empty());
    assert_eq!(before.messages[0].target_ids, [member.clone()]);
    let answer = if work {
        json!({"jobId":"intro","summary":"首页简介","reply":"首页简介","completed":true,"blocker":"","evidence":[]})
    } else {
        json!("我会先看你想做哪一类项目。")
    };
    frame.answer.send(answer).unwrap();
    let snapshot = timeout(Duration::from_secs(4), async {
        loop {
            let current = room.team.snapshot(None).await.unwrap();
            if !current.messages[0].receipts.is_empty() {
                break current;
            }
            tokio::time::sleep(Duration::from_millis(25)).await;
        }
    })
    .await
    .expect("成员首段已返回，但服务仍在等待流结束才写入阅读回执");
    assert_eq!(snapshot.messages.len(), 1);
    assert_eq!(snapshot.turn(&source).unwrap().status, "running");
    let receipt = &snapshot.messages[0].receipts[0];
    assert_eq!(receipt.member_id, member);
    let repo = TeamRepository::new(&room.db, Arc::new(Semaphore::new(4)));
    let saved = repo.read().await.unwrap();
    assert_eq!(saved.messages[0].receipts[0].request_id, receipt.request_id);
    frame.finish.send(Ok(())).unwrap();
    let done = terminal(&room.team, &source).await;
    assert_eq!(done.status, "done");
    assert!(done.usage.iter().any(|u| u.request_id == receipt.request_id
        && u.member_id == member
        && u.phase == if work { "work" } else { "reply" }));
    let after = room.team.snapshot(None).await.unwrap();
    assert_eq!(after.messages[0].receipts.len(), 1);
    assert_eq!(after.messages[0].receipts[0].at, receipt.at);
    room.stop().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn reply_is_read_before_terminal_chunk() {
    streaming_member(false).await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
#[ignore = "bundled agent + isolated loopback model"]
async fn work_is_read_before_terminal_chunk() {
    streaming_member(true).await;
}

async fn cancelled_reply(first: &str, expected: usize) {
    let mut room = RoomRun::new().await;
    let member = room.room.leader_id.clone();
    let source = room.send("你怎么看？", vec![], None).await;
    room.plan(&source)
        .await
        .send(json!({"mode":"reply","memberIds":[member]}));
    let frame = room.next().await;
    frame.answer.send(json!(first)).unwrap();
    if expected > 0 {
        timeout(Duration::from_secs(4), async {
            while room.team.snapshot(None).await.unwrap().messages[0]
                .receipts
                .is_empty()
            {
                tokio::time::sleep(Duration::from_millis(25)).await;
            }
        })
        .await
        .unwrap();
    } else {
        tokio::time::sleep(Duration::from_millis(200)).await;
    }
    assert_eq!(
        room.team.snapshot(None).await.unwrap().messages[0]
            .receipts
            .len(),
        expected
    );
    room.team
        .change(TeamAction::Cancel {
            turn_id: source.clone(),
        })
        .await
        .unwrap();
    let _ = frame.finish.send(Ok(()));
    assert_eq!(terminal(&room.team, &source).await.status, "cancelled");
    let after = room.team.snapshot(None).await.unwrap();
    assert_eq!(after.messages.len(), 1);
    assert_eq!(after.messages[0].receipts.len(), expected);
    room.stop().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn cancelling_after_metadata_and_whitespace_does_not_mark_read() {
    cancelled_reply("   ", 0).await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn cancelling_after_content_retains_the_first_read_without_a_reply() {
    cancelled_reply("我的看法是", 1).await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn provider_error_keeps_only_receipts_for_actual_content() {
    for (text, expected) in [("", 0), ("我会先看", 1)] {
        let mut room = RoomRun::new().await;
        let member = room.room.leader_id.clone();
        let source = room.send("你怎么看？", vec![], None).await;
        room.plan(&source)
            .await
            .send(json!({"mode":"reply","memberIds":[member]}));
        let frame = room.next().await;
        frame.answer.send(json!(text)).unwrap();
        frame.finish.send(Err("provider error")).unwrap();
        let result = terminal(&room.team, &source).await;
        assert_eq!(result.status, "failed");
        let snapshot = room.team.snapshot(None).await.unwrap();
        assert_eq!(snapshot.messages[0].receipts.len(), expected);
        assert!(snapshot.messages.iter().all(|m| m.author.is_none()));
        room.stop().await;
    }
}
