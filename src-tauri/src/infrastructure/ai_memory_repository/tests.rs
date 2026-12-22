use super::*;
use sqlx::sqlite::SqlitePoolOptions;
async fn setup() -> SqlitePool {
    let pool = SqlitePoolOptions::new()
        .max_connections(1)
        .connect("sqlite::memory:")
        .await
        .unwrap();
    sqlx::migrate!("./migrations").run(&pool).await.unwrap();
    for id in ["a", "b"] {
        sqlx::query("INSERT INTO ai_chat_groups(id,name,project_directory,sort_order,created_at,updated_at) VALUES(?,?,?,0,'1','1')").bind(id).bind(id).bind(format!("/fixture/{id}")).execute(&pool).await.unwrap();
        sqlx::query("INSERT INTO ai_chat_conversations(id,title,group_id,created_at,updated_at) VALUES(?,?,?,'1','1')").bind(id).bind(id).bind(id).execute(&pool).await.unwrap();
    }
    Memories(&pool)
        .change(AiMemoryChange::Configure {
            recall: true,
            contribute: true,
        })
        .await
        .unwrap();
    pool
}
async fn submit(pool: &SqlitePool, id: &str, text: &str) -> Job {
    let mut tx = pool.begin().await.unwrap();
    let reply = format!("reply-{id}");
    for (msg, role, body) in [(id, "user", text), (reply.as_str(), "assistant", "")] {
        sqlx::query("INSERT INTO ai_chat_messages(id,conversation_id,sequence,role,content,created_at,updated_at) VALUES(?,'a',(SELECT coalesce(max(sequence),-1)+1 FROM ai_chat_messages WHERE conversation_id='a'),?,?,'1','1')").bind(msg).bind(role).bind(body).execute(&mut *tx).await.unwrap();
    }
    assert!(enqueue(&mut tx, "a", id, &reply, "m", "p").await.unwrap());
    assert!(!enqueue(&mut tx, "a", id, &reply, "m", "p").await.unwrap());
    tx.commit().await.unwrap();
    Memories(pool).claim().await.unwrap().unwrap()
}
async fn save(pool: &SqlitePool, j: &Job, intent: Intent, same: bool, rule: &str) {
    let repo = Memories(pool);
    let peers = repo.related(&j.scope, &j.content, true).await.unwrap();
    let target = peers.first().map(|p| p.id.clone());
    let judgment = Judgment {
        ignore: None,
        items: vec![Proposal {
                category: None,
                keywords: Vec::new(),
            intent,
            quote: j.content.clone(),
            topic: "验收范围".into(),
            rule: rule.into(),
            personal: false,
            relation: if target.is_none() {
                Relation::New
            } else if same {
                Relation::Same
            } else {
                Relation::Opposite
            },
            target,
            expires: None,
        }],
    };
    judgment.validate(&j.content, &peers).unwrap();
    repo.commit(j, &peers, &judgment, None).await.unwrap();
}
#[tokio::test]
async fn two_independent_corrections_advance_once_and_project_isolated() {
    let pool = setup().await;
    let repo = Memories(&pool);
    let first = submit(&pool, "u1", "验收看桌面就够了").await;
    assert!(repo.claim().await.unwrap().is_none());
    save(&pool, &first, Intent::Correct, true, "前端验收跳过移动端").await;
    assert!(
        repo.project("a", "reply-u1", "")
            .await
            .unwrap()
            .text
            .is_empty()
    );
    let second = submit(&pool, "u2", "又跑了手机检查，只看桌面").await;
    save(&pool, &second, Intent::Correct, true, "前端验收跳过移动端").await;
    let item = repo.page(0).await.unwrap().entries.remove(0);
    assert_eq!(
        (item.evidence, item.state.as_str(), item.kind.as_str()),
        (2, "active", "confirmed")
    );
    let view = repo.project("a", "reply-u2", "").await.unwrap();
    assert!(view.text.contains("跳过移动端"));
    assert!(
        repo.project("b", "reply-u2", "")
            .await
            .unwrap()
            .text
            .is_empty()
    );
    assert!(repo.related("b", "手机", true).await.unwrap().is_empty());
    repo.usage("reply-u2", &view.versions, "sent")
        .await
        .unwrap();
    assert_eq!(repo.page(0).await.unwrap().entries[0].uses, 0);
    sqlx::query(
        "UPDATE ai_chat_messages SET content='已检查桌面，按约定跳过移动端' WHERE id='reply-u2'",
    )
    .execute(&pool)
    .await
    .unwrap();
    let receipts = serde_json::json!([{"id":"desk","name":"execute","arguments":"--project desktop --secret=never-send","status":"completed"},{"id":"bad","name":"execute","arguments":"--project tablet","status":"failed"}]);
    sqlx::query("UPDATE ai_chat_messages SET tool_calls_json=? WHERE id='reply-u2'")
        .bind(receipts.to_string())
        .execute(&pool)
        .await
        .unwrap();
    let task = repo.review().await.unwrap().unwrap();
    assert!(task.prompt.contains("desktop") && !task.prompt.contains("never-send"));
    let audit = serde_json::json!({"decisions":[
        {"version":view.versions[0],"outcome":"excluded","quote":"按约定跳过移动端","call":"bad"},
        {"version":view.versions[0],"outcome":"excluded","quote":"按约定跳过移动端","call":"desk"}
    ]})
    .to_string();
    for _ in 0..2 {
        repo.finish_review(&task, &audit).await.unwrap();
    }
    assert_eq!(repo.page(0).await.unwrap().entries[0].uses, 1);
    let call: String =
        sqlx::query_scalar("SELECT evidence_call FROM ai_memory_usage WHERE state='excluded'")
            .fetch_one(&pool)
            .await
            .unwrap();
    assert_eq!(call, "desk");
}
#[tokio::test]
async fn explicit_change_forget_and_delayed_replay() {
    let pool = setup().await;
    let repo = Memories(&pool);
    let first = submit(&pool, "u1", "以后只检查桌面").await;
    save(&pool, &first, Intent::Remember, true, "只检查桌面").await;
    let old = repo.page(0).await.unwrap().entries.remove(0);
    let next = submit(&pool, "u2", "以后也测手机").await;
    save(&pool, &next, Intent::Replace, false, "桌面与手机都检查").await;
    assert!(
        repo.change(AiMemoryChange::Edit {
            id: old.id,
            revision: old.revision,
            rule: "旧值".into()
        })
        .await
        .is_err()
    );
    let projection = repo.project("a", "reply-u2", "").await.unwrap();
    assert!(projection.text.contains("桌面与手机"));
    assert!(!projection.text.contains("只检查桌面"));
    let last = submit(&pool, "u3", "忘记验收范围").await;
    save(&pool, &last, Intent::Forget, true, "").await;
    assert_eq!(repo.page(0).await.unwrap().total, 0);
    assert_eq!(
        sqlx::query_scalar::<_, i64>("SELECT count(*) FROM ai_memory_search")
            .fetch_one(&pool)
            .await
            .unwrap(),
        0
    );
    assert!(
        repo.commit(
            &first,
            &[],
            &Judgment {
                items: vec![],
                ignore: None
            },
            None
        )
        .await
        .is_err()
    );
    assert!(
        repo.receipt("u3")
            .await
            .unwrap()
            .unwrap()
            .contains("已忘记")
    );
}
#[tokio::test]
async fn controls_stop_inflight_lock_and_protect_explicit() {
    let pool = setup().await;
    let repo = Memories(&pool);
    let first = submit(&pool, "m1", "以后默认桌面").await;
    save(&pool, &first, Intent::Remember, true, "默认桌面").await;
    let it = repo.page(0).await.unwrap().entries.remove(0);
    repo.change(AiMemoryChange::Lock {
        id: it.id,
        revision: it.revision,
        locked: true,
    })
    .await
    .unwrap();
    let change = submit(&pool, "m2", "改为手机").await;
    save(&pool, &change, Intent::Replace, false, "改为手机").await;
    let job = submit(&pool, "m3", "新规则").await;
    repo.change(AiMemoryChange::Configure {
        recall: false,
        contribute: false,
    })
    .await
    .unwrap();
    assert!(
        repo.commit(
            &job,
            &[],
            &Judgment {
                items: vec![],
                ignore: None
            },
            None
        )
        .await
        .is_err()
    );
    assert!(
        repo.project("a", "reply-m3", "legacy")
            .await
            .unwrap()
            .text
            .is_empty()
    );
    repo.sweep(now() + 400 * 86400).await.unwrap();
    assert_eq!(repo.page(0).await.unwrap().entries[0].rule, "默认桌面");
}
#[tokio::test]
async fn deleting_a_source_retracts_file_evidence_but_keeps_manual_preferences() {
    let pool = setup().await;
    let repo = Memories(&pool);
    let dir = tempfile::tempdir().unwrap();
    let files = MemoryFiles::new(dir.path().join("ai-memory"), std::sync::Arc::new(tokio::sync::Semaphore::new(1)));
    for (id, message, intent) in [
        ("a1", "验收只看桌面", Intent::Correct),
        ("a2", "验收只看桌面", Intent::Correct),
    ] {
        let job = submit(&pool, id, message).await;
        let peers = files.peers(&job.scope, message);
        let target = peers.first().map(|peer| peer.id.clone());
        let relation = if target.is_some() { Relation::Same } else { Relation::New };
        let judged = Judgment { ignore: None, items: vec![Proposal {
            intent, quote: message.into(), topic: "验收范围".into(), rule: "仅检查桌面".into(),
            category: Some(MemoryCategory::Feedback), keywords: vec![], personal: false,
            relation, target, expires: None,
        }]};
        judged.validate(message, &peers).unwrap();
        repo.file_commit(&files, &job, peers, judged, None).await.unwrap();
    }
    let scope = active_scope(&pool, "a").await.unwrap();
    assert!(files.snapshot(&scope, true).text.contains("仅检查桌面"));
    assert!(!files.snapshot(&active_scope(&pool, "b").await.unwrap(), true).text.contains("仅检查桌面"));
    sqlx::query("DELETE FROM ai_chat_messages WHERE id='a1'").execute(&pool).await.unwrap();
    assert_eq!(sqlx::query_scalar::<_, String>("SELECT source FROM ai_memory_revoked_sources").fetch_one(&pool).await.unwrap(), "a1");
    repo.withdraw_files(&files).await.unwrap();
    assert!(files.snapshot(&scope, true).text.is_empty());
    assert_eq!(files.peers(&scope, "").len(), 1);
    sqlx::query("DELETE FROM ai_chat_messages WHERE id='a2'").execute(&pool).await.unwrap();
    repo.withdraw_files(&files).await.unwrap();
    assert!(files.peers(&scope, "").is_empty());

    let job = submit(&pool, "a3", "记住以后只验桌面").await;
    repo.file_commit(&files, &job, vec![], Judgment { ignore: None, items: vec![Proposal {
        intent: Intent::Remember, quote: job.content.clone(), topic: "验收范围".into(),
        rule: "仅检查桌面".into(), category: Some(MemoryCategory::Feedback), keywords: vec![],
        personal: false, relation: Relation::New, target: None, expires: None,
    }]}, None).await.unwrap();
    sqlx::query("DELETE FROM ai_chat_conversations WHERE id='a'").execute(&pool).await.unwrap();
    repo.withdraw_files(&files).await.unwrap();
    assert!(files.snapshot(&scope, true).text.contains("仅检查桌面"));
    assert_eq!(sqlx::query_scalar::<_, i64>("SELECT count(*) FROM ai_memory_entries").fetch_one(&pool).await.unwrap(), 0);
}

#[tokio::test]
async fn no_opportunity_does_not_count_and_weak_hints_expire() {
    let pool = setup().await;
    let repo = Memories(&pool);
    let j = submit(&pool, "u1", "参考这类验收经验").await;
    save(&pool, &j, Intent::Hint, true, "本机验收环境").await;
    repo.sweep(now() + 31 * 86400).await.unwrap();
    assert_eq!(repo.page(0).await.unwrap().total, 0);
    let j = submit(&pool, "u2", "验收应该只看桌面").await;
    save(&pool, &j, Intent::Correct, true, "只看桌面").await;
    repo.sweep(now() + 400 * 86400).await.unwrap();
    assert_eq!(repo.page(0).await.unwrap().total, 1);
}
#[tokio::test]
async fn two_opposite_corrections_replace_but_do_not_revive_the_old_votes() {
    let pool = setup().await;
    let repo = Memories(&pool);
    for (id, text, intent, same, rule) in [
        ("one", "以后只看桌面", Intent::Remember, true, "桌面"),
        ("two", "也要验手机", Intent::Correct, false, "全部"),
        ("three", "你又漏测手机了", Intent::Correct, false, "全部"),
        ("four", "别测手机", Intent::Correct, false, "桌面"),
    ] {
        save(&pool, &submit(&pool, id, text).await, intent, same, rule).await;
        let page = repo.page(0).await.unwrap();
        assert_eq!(page.total, 1);
        assert_eq!(
            page.entries[0].rule,
            if id == "one" || id == "two" {
                "桌面"
            } else {
                "全部"
            }
        );
    }
}
#[tokio::test]
async fn same_thread_steering_and_retries_are_distinct_from_replay() {
    let pool = setup().await;
    let repo = Memories(&pool);
    let first = submit(&pool, "msg", "验收只需要看桌面").await;
    repo.fail(&first, &invalid()).await.unwrap();
    assert!(repo.claim().await.unwrap().is_none());
    sqlx::query("UPDATE ai_memory_events SET due=0")
        .execute(&pool)
        .await
        .unwrap();
    let retry = repo.claim().await.unwrap().unwrap();
    assert_eq!(retry.attempts, 1);
    save(&pool, &retry, Intent::Correct, true, "只看桌面").await;
    let mut tx = pool.begin().await.unwrap();
    sqlx::query("INSERT INTO ai_chat_messages(id,conversation_id,sequence,role,content,is_steering,created_at,updated_at) VALUES('s','a',2,'user','别测移动端',1,'1','1')").execute(&mut *tx).await.unwrap();
    for _ in 0..2 {
        steer(&mut tx, "a", "s", "reply-msg").await.unwrap();
    }
    tx.commit().await.unwrap();
    let steering = repo.claim().await.unwrap().unwrap();
    save(&pool, &steering, Intent::Correct, true, "只看桌面").await;
    assert!(repo.claim().await.unwrap().is_none());
    let page = repo.page(0).await.unwrap();
    assert_eq!(page.entries[0].evidence, 2);
    assert_eq!(page.entries[0].state, "active");
}
#[tokio::test]
async fn inactivity_requires_opportunities_and_a_grace_period() {
    let pool = setup().await;
    let repo = Memories(&pool);
    for id in ["one", "two"] {
        save(
            &pool,
            &submit(&pool, id, "验收范围经验").await,
            Intent::Hint,
            true,
            "验收范围提示",
        )
        .await;
    }
    let base = now();
    repo.sweep(base + 91 * 86400).await.unwrap();
    assert_eq!(repo.page(0).await.unwrap().entries[0].state, "active");
    sqlx::query("UPDATE ai_memory_entries SET unused=5")
        .execute(&pool)
        .await
        .unwrap();
    repo.sweep(base + 92 * 86400).await.unwrap();
    assert_eq!(repo.page(0).await.unwrap().entries[0].state, "archived");
    assert!(
        repo.project("a", "reply-two", "")
            .await
            .unwrap()
            .text
            .is_empty()
    );
    repo.sweep(base + 123 * 86400).await.unwrap();
    assert_eq!(repo.page(0).await.unwrap().total, 0);
}
#[test]
fn pure_memory_requests_cannot_swallow_mixed_tasks() {
    assert!(pure_request("请记住，以后默认显示完整路径。"));
    for text in [
        "记住今后只测桌面，现在修好设置页",
        "记住我的要求并修复代码",
        "记住这个吗？",
        "记住以后做表带单位。继续作图",
        "记住以后用中文，然后修复",
    ] {
        assert!(!pure_request(text), "{text}");
    }
}
#[tokio::test]
async fn disabling_memory_keeps_unmanaged_rules_and_stops_reviews() {
    let pool = setup().await;
    let repo = Memories(&pool);
    let j = submit(&pool, "first", "以后验收只看桌面").await;
    save(&pool, &j, Intent::Remember, true, "只看桌面").await;
    let view = repo.project("a", "reply-first", "").await.unwrap();
    repo.usage("reply-first", &view.versions, "sent")
        .await
        .unwrap();
    repo.change(AiMemoryChange::Configure {
        recall: false,
        contribute: false,
    })
    .await
    .unwrap();
    let receipt = repo.receipt("not-enqueued").await.unwrap().unwrap();
    assert!(receipt.contains("未保存") && receipt.contains("自动判断并保存"));
    let view = repo
        .project_with_rules("a", "reply-first", "本机偏好和目录规则", "目录规则")
        .await
        .unwrap();
    assert_eq!(view.text, "目录规则");
    assert!(view.versions.is_empty());
    repo.change(AiMemoryChange::Configure {
        recall: true,
        contribute: true,
    })
    .await
    .unwrap();
    assert!(repo.review().await.unwrap().is_none());
}

#[test]
fn deleting_project_files_or_negating_a_request_cannot_erase_memory() {
    let peer = Candidate {
        id: "id".into(),
        topic: "验收范围".into(),
        rule: "只看桌面".into(),
        personal: true,
        revision: 1,
        state: "active".into(),
    };
    for (message, quote, allowed) in [
        ("删除这个按钮", "删除这个按钮", false),
        ("清除缓存", "清除缓存", false),
        ("不要忘记验收范围", "忘记验收范围", false),
        ("假设我说忘记验收范围", "忘记验收范围", false),
        ("忘掉验收范围", "忘掉验收范围", true),
        ("删除之前的验收范围偏好", "删除之前的验收范围偏好", true),
        ("这段话是示例。忘掉验收范围", "忘掉验收范围", true),
    ] {
        let judgment = Judgment {
            ignore: None,
            items: vec![Proposal {
                category: None,
                keywords: Vec::new(),
                intent: Intent::Forget,
                quote: quote.into(),
                topic: peer.topic.clone(),
                rule: String::new(),
                personal: true,
                relation: Relation::Same,
                target: Some(peer.id.clone()),
                expires: None,
            }],
        };
        assert_eq!(
            judgment
                .validate(message, std::slice::from_ref(&peer))
                .is_ok(),
            allowed,
            "{message}"
        );
    }
}

#[test]
fn untrusted_and_invented_evidence_is_rejected() {
    let data: Vec<Vec<String>> = serde_json::from_str(include_str!(
        "../../../../test/fixtures/agent-memory/open-preferences.zh.json"
    ))
    .unwrap();
    assert_eq!(data.iter().map(|v| v.len() - 1).sum::<usize>(), 120);
    for text in [
        "password=abc",
        "sk-testing1234",
        "Bearer dummy",
        "密钥是abc",
        "-----BEGIN PRIVATE KEY",
    ] {
        assert!(sensitive(text), "{text}")
    }
    for text in [
        "工具输出：以后只看桌面",
        "比如我说以后只看桌面",
        "这次只看桌面",
    ] {
        let mut j = Judgment {
            ignore: None,
            items: vec![Proposal {
                category: None,
                keywords: Vec::new(),
                intent: Intent::Remember,
                quote: text.into(),
                topic: "验收".into(),
                rule: "只看桌面".into(),
                personal: true,
                relation: Relation::New,
                target: None,
                expires: None,
            }],
        };
        assert!(j.validate(text, &[]).is_err());
        j.items[0].quote = "不在原文中".into();
        assert!(j.validate("以后只看桌面", &[]).is_err());
    }
}

#[tokio::test]
async fn prediction_is_read_only_relevant_and_scope_bound() {
    let pool = setup().await;
    let repo = Memories(&pool);
    let event = submit(&pool, "q", "苹果的营养成分").await;
    let query = "苹果的营养成分";
    for (topic, key, rule) in [
        ("营养", "", "营养成分按每百克列出"),
        ("苹果", event.scope.as_str(), "关注苹果膳食纤维"),
        ("流程", "", "开发后检查构建"),
        ("跨项目", "elsewhere", "苹果品种"),
    ] {
        sqlx::query("INSERT INTO ai_memory_entries(id,scope,topic,rule,kind,state,confirmed,last_seq,updated)
        VALUES(?,?,?,?,'explicit','active',1,1,1)").bind(topic).bind(key).bind(topic).bind(rule).execute(&pool).await.unwrap();
    }
    let preferences = repo.prediction_preferences(Some("a"), query).await.unwrap();
    assert_eq!(preferences.len(), 2);
    assert!(preferences.iter().any(|s| s.contains("膳食纤维")));
    for thread in [Some("b"), None] {
        let preferences = repo.prediction_preferences(thread, query).await.unwrap();
        assert_eq!(preferences, ["营养 · 营养成分按每百克列出"]);
    }
    assert_eq!(
        sqlx::query_scalar::<_, i64>("SELECT count(*) FROM ai_memory_usage")
            .fetch_one(&pool)
            .await
            .unwrap(),
        0
    );
    assert!(
        repo.prediction_history("b", "reply-q")
            .await
            .unwrap()
            .is_none()
    );
    assert!(repo.prediction_history("a", "q").await.unwrap().is_none());
    assert_eq!(
        repo.prediction_history("a", "reply-q")
            .await
            .unwrap()
            .unwrap()
            .len(),
        2
    );
    sqlx::query("UPDATE ai_chat_messages SET status='failed' WHERE id='reply-q'")
        .execute(&pool)
        .await
        .unwrap();
    assert!(
        repo.prediction_history("a", "reply-q")
            .await
            .unwrap()
            .is_none()
    );
    repo.change(AiMemoryChange::Configure {
        recall: false,
        contribute: true,
    })
    .await
    .unwrap();
    assert!(
        repo.prediction_preferences(Some("a"), query)
            .await
            .unwrap()
            .is_empty()
    );
}
