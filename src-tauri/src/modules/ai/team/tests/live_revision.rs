use super::*;

mod early_reads;
mod next_day;
mod speech;
use crate::infrastructure::ai_team_repository::TeamRepository;
use crate::modules::ai::{AiService, chat::AiChatService};
use tokio::sync::{mpsc, oneshot};
use tokio::time::timeout;

struct RequestFrame {
    data: Value,
    has_tools: bool,
    style_guides: [bool; 2],
    correcting_plan: bool,
    settings: Value,
    answer: oneshot::Sender<Value>,
    finish: oneshot::Sender<Result<(), &'static str>>,
}
impl RequestFrame {
    fn send(self, value: Value) {
        self.answer.send(value).expect("执行在回复前意外停止");
    }
    fn done(self, text: &str) {
        let id = self.data["jobId"].clone();
        self.send(json!({"jobId":id,"summary":text,"reply":text,"completed":true,"blocker":"","evidence":[]}));
    }
    fn ask(self, problem: &str, request: Value) {
        let id = self.data["jobId"].clone();
        self.send(json!({"jobId":id,"summary":"等待本轮交接","completed":false,"blocker":problem,"evidence":[],"coordination":request}));
    }
}
async fn model(
    req: Request<Incoming>,
    sender: mpsc::Sender<RequestFrame>,
) -> Result<
    Response<http_body_util::combinators::UnsyncBoxBody<Bytes, std::convert::Infallible>>,
    std::convert::Infallible,
> {
    use futures::StreamExt;
    use hyper::body::Frame;
    let body: Value =
        serde_json::from_slice(&req.into_body().collect().await.unwrap().to_bytes()).unwrap();
    let data = body["messages"]
        .as_array()
        .unwrap()
        .iter()
        .rev()
        .filter(|m| m["role"] == "user")
        .flat_map(|m| {
            let c = &m["content"];
            c.as_str().into_iter().chain(
                c.as_array()
                    .into_iter()
                    .flatten()
                    .filter_map(|p| p["text"].as_str()),
            )
        })
        .flat_map(str::lines)
        .filter_map(|line| serde_json::from_str::<Value>(line).ok())
        .find(|v| {
            v["members"].is_array()
                && (v["sourceId"].is_string()
                    || v["teamSourceId"].is_string()
                    || v["reports"].is_array())
        })
        .unwrap_or(Value::Null);
    if data.is_null() {
        eprintln!(
            "unparsed isolated request {:?}",
            body["messages"]
                .as_array()
                .unwrap()
                .iter()
                .map(|m| (
                    &m["role"],
                    m["content"]
                        .to_string()
                        .chars()
                        .rev()
                        .take(150)
                        .collect::<String>()
                ))
                .collect::<Vec<_>>()
        );
    }
    let has_tools = body["tools"].as_array().is_some_and(|v| !v.is_empty());
    let prompt = body["messages"].to_string();
    let style_guides = [
        prompt.contains("先给结论，省略客套和重复说明"),
        prompt.contains("用日常语言解释依据，复杂内容分步说清"),
    ];
    let correcting_plan = prompt.contains("请根据校验错误修正提案");
    let mut settings = body;
    settings.as_object_mut().unwrap().retain(|k, _| {
        matches!(
            k.as_str(),
            "model"
                | "max_tokens"
                | "max_completion_tokens"
                | "max_output_tokens"
                | "temperature"
                | "top_p"
                | "frequency_penalty"
                | "presence_penalty"
                | "team_fixture"
        )
    });
    let (answer, rx) = oneshot::channel();
    let (finish, release) = oneshot::channel();
    let _ = sender
        .send(RequestFrame {
            data,
            answer,
            finish,
            has_tools,
            style_guides,
            correcting_plan,
            settings,
        })
        .await;
    let text = rx.await.unwrap_or_else(|_| json!("本次已撤销"));
    let first = json!({"id":"local","object":"chat.completion.chunk","created":1,"model":"model-one","choices":[{"index":0,"delta":{"role":"assistant","content":text.as_str().map(str::to_owned).unwrap_or_else(||text.to_string())},"finish_reason":null}]});
    let last = json!({"id":"local","object":"chat.completion.chunk","created":1,"model":"model-one","choices":[{"index":0,"delta":{},"finish_reason":"stop"}],"usage":{"prompt_tokens":100,"completion_tokens":10,"total_tokens":110}});
    let body =
        futures::stream::once(
            async move { Ok(Frame::data(Bytes::from(format!("data: {first}\n\n")))) },
        )
        .chain(futures::stream::once(async move {
            let last = match release.await {
                Ok(Err(message)) => json!({"error":{"message":message}}),
                _ => last,
            };
            Ok(Frame::data(Bytes::from(format!(
                "data: {last}\n\ndata: [DONE]\n\n"
            ))))
        }));
    Ok(Response::builder()
        .header("content-type", "text/event-stream")
        .body(http_body_util::StreamBody::new(body).boxed_unsync())
        .unwrap())
}

struct RoomRun {
    db: Persistence,
    chat: AiChatService,
    ai: Arc<AiService>,
    web: Arc<WebSearchService>,
    team: TeamService,
    room: TeamRoom,
    inbox: mpsc::Receiver<RequestFrame>,
    server: tokio::task::JoinHandle<()>,
    _dir: tempfile::TempDir,
}
impl RoomRun {
    async fn new() -> Self {
        let (tx, rx) = mpsc::channel(8);
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let url = format!("http://{}/v1", listener.local_addr().unwrap());
        let server = tokio::spawn(async move {
            let mut clients = tokio::task::JoinSet::new();
            loop {
                tokio::select! {
                    Some(_)=clients.join_next(),if !clients.is_empty()=>{},
                    Ok((stream,_))=listener.accept()=>{
                        let tx=tx.clone();
                        clients.spawn(async move{
                            let _=http1::Builder::new().serve_connection(TokioIo::new(stream),service_fn(move|request|model(request,tx.clone()))).await;
                        });
                    }
                }
            }
        });
        let (dir, chat, ai, model, _) = fixture(&url).await;
        let db = Persistence::for_test(
            &dir.path().join("catalog.sqlite"),
            Arc::new(TestDataProtector),
        )
        .await;
        let web =
            Arc::new(WebSearchService::new(WebSearchRepository::from_persistence(&db)).unwrap());
        let team = TeamService::new(
            &db,
            Arc::new(Semaphore::new(4)),
            TaskRegistry::default(),
            chat.clone(),
            ai.clone(),
            web.clone(),
        );
        let (state, _) = setup();
        for (i, mut member) in state.members.into_iter().enumerate() {
            member.model_id = model.id.clone();
            member.style = if i == 1 {
                "简短干练"
            } else {
                "耐心细致"
            }
            .into();
            member.read_only = i == 1;
            team.change(TeamAction::SaveMember { member })
                .await
                .unwrap();
        }
        let mut room = state.rooms[0].clone();
        room.version = 0;
        room.about = "项目资料甲：春季首版".into();
        let state = team.change(TeamAction::SaveRoom { room }).await.unwrap();
        Self {
            team,
            room: state.rooms[0].clone(),
            _dir: dir,
            db,
            chat,
            ai,
            web,
            server,
            inbox: rx,
        }
    }

    async fn next(&mut self) -> RequestFrame {
        let frame = timeout(Duration::from_secs(30), self.inbox.recv())
            .await
            .expect("等待本机请求超时")
            .unwrap();
        let data = &frame.data;
        assert_ne!(data, &Value::Null, "请求没有群组原始载荷");
        assert!(!data.to_string().contains("隔离群乙的标记"));
        eprintln!(
            "local request source={} speaker={} step={} plan={} tools={}",
            data.get("sourceId")
                .or_else(|| data.get("teamSourceId"))
                .unwrap_or(&data["taskId"]),
            data["myMemberId"],
            data["jobId"],
            data["planVersion"],
            frame.has_tools
        );
        frame
    }

    async fn send(&self, text: &str, mentions: Vec<String>, quote_id: Option<String>) -> String {
        let source = id();
        let mut body = String::new();
        if !mentions.is_empty() {
            let state = self.team.snapshot(None).await.unwrap();
            for selected in &mentions {
                let member = state.members.iter().find(|m| &m.id == selected).unwrap();
                body.push_str(&format!("@{} ", member.name));
            }
        }
        body.push_str(text);
        self.team
            .change(TeamAction::Send {
                id: source.clone(),
                room_id: self.room.id.clone(),
                generation: self.room.generation,
                text: body,
                mentions,
                materials: vec![],
                file_ids: vec![],
                quote_id,
                quote_file_id: None,
            })
            .await
            .unwrap();
        source
    }

    async fn plan(&mut self, id: &str) -> RequestFrame {
        let frame = self.next().await;
        assert!(!frame.has_tools);
        assert_eq!(frame.data["sourceId"], id);
        frame
    }

    async fn stop(self) {
        self.team.shutdown();
        self.team.join().await;
        self.chat.shutdown();
        self.chat.wait_for_shutdown().await;
        self.server.abort();
        let _ = self.server.await;
        assert!(self.inbox.is_empty());
    }

    async fn reopen_tomorrow(&mut self) {
        self.team.shutdown();
        self.team.join().await;
        let repo = TeamRepository::new(&self.db, Arc::new(Semaphore::new(4)));
        let mut state = repo.read().await.unwrap();
        let yesterday = (chrono::Utc::now() - chrono::Duration::days(1)).to_rfc3339();
        for message in &mut state.messages {
            message.created_at = yesterday.clone();
        }
        for t in &mut state.turns {
            t.created_at = yesterday.clone();
        }
        let mut other = state.rooms[0].clone();
        other.id = id();
        other.version = 0;
        other.name = "隔离群乙".into();
        let other_id = other.id.clone();
        state.change(TeamAction::SaveRoom { room: other }).unwrap();
        let key = id();
        state
            .change(TeamAction::Send {
                id: key.clone(),
                room_id: other_id,
                generation: 0,
                text: "隔离群乙的标记".into(),
                mentions: vec![],
                materials: vec![],
                file_ids: vec![],
                quote_id: None,
                quote_file_id: None,
            })
            .unwrap();
        state.turn_mut(&key).unwrap().status = "cancelled".into();
        let prev = state.revision;
        state.revision += 1;
        repo.write(&state, prev).await.unwrap();
        self.team = TeamService::new(
            &self.db,
            Arc::new(Semaphore::new(4)),
            TaskRegistry::default(),
            self.chat.clone(),
            self.ai.clone(),
            self.web.clone(),
        );
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
#[ignore = "bundled agent + isolated loopback model"]
async fn team_quoted_handoff_next_day_reaches_a_new_member_without_another_question() {
    let mut r = RoomRun::new().await;
    let designer = r.room.member_ids[1].clone();
    let engineer = r.room.member_ids[2].clone();
    let first = r
        .send(
            "请设计登录页面，支持邮箱和验证码",
            vec![designer.clone()],
            None,
        )
        .await;
    r.plan(&first)
        .await
        .send(json!({"mode":"reply","memberIds":[designer]}));
    let ask = r.next().await;
    assert_eq!(ask.data["myMemberId"], designer);
    assert!(!ask.has_tools);
    ask.send(json!("我先做邮箱验证码入口。配色有偏好吗？"));
    let done = terminal(&r.team, &first).await;
    assert!(done.task_id.is_none());
    let quote = r
        .team
        .snapshot(None)
        .await
        .unwrap()
        .messages
        .last()
        .unwrap()
        .id
        .clone();
    r.reopen_tomorrow().await;
    let second = r
        .send(
            "配色你看着办，按上文继续制作",
            vec![engineer.clone()],
            Some(quote.clone()),
        )
        .await;
    let plan = r.plan(&second).await;
    assert_eq!(plan.data["quoteId"], quote);
    let check = |history: &Value| {
        let text = history.to_string();
        for goal in [
            "邮箱和验证码",
            "配色有偏好吗",
            "项目资料甲",
            "春季首版",
            quote.as_str(),
        ] {
            assert!(text.contains(goal), "未包含必需的公开上下文 {goal}");
        }
        assert!(!text.contains("隔离群乙的标记"));
    };
    check(&plan.data["publicHistory"]);
    plan.send(json!({"mode":"selected","memberIds":[engineer],"reason":"按用户指定工作","title":"完成登录页",
        "jobs":[{"id":"login","memberId":engineer,"goal":"完成登录页面","proof":"text","acceptance":"保留邮箱验证码","dependsOn":[]}]}));
    let execution = r.next().await;
    assert_eq!(execution.data["myMemberId"], engineer);
    assert_eq!(execution.data["teamSourceId"], second);
    assert!(execution.has_tools);
    check(&execution.data["history"]);
    execution.done("登录页用蓝白配色，保留邮箱和验证码。");
    let work = terminal(&r.team, &second).await;
    assert_eq!(work.status, "done");
    assert_eq!(work.jobs.len(), 1);
    let praise = r.send("干得不错", vec![], None).await;
    let route = r.plan(&praise).await;
    assert!(route.data["publicHistory"].to_string().contains("蓝白配色"));
    route.send(json!({"mode":"reply","memberIds":[engineer]}));
    let speech = r.next().await;
    assert_eq!(speech.data["myMemberId"], engineer);
    speech.send(json!("谢谢认可！"));
    assert!(terminal(&r.team, &praise).await.task_id.is_none());
    let state = r.team.snapshot(None).await.unwrap();
    assert_eq!(state.notes.len(), 1);
    assert_eq!(state.messages.last().unwrap().body, "谢谢认可！");
    speech::record_dialogue(&state);
    assert_eq!(
        state.turns.iter().filter(|t| t.task_id.is_some()).count(),
        1
    );
    assert_eq!(
        state
            .messages
            .iter()
            .filter(|m| m.room_id == r.room.id)
            .count(),
        6
    );
    eprintln!(
        "day=+1 fixture, one room switch, quote={quote}, first={first} next={second} task=1 praiseTasks=0"
    );
    r.stop().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
#[ignore = "bundled agent + isolated loopback model"]
async fn team_revision_waits_for_kept_member_and_synthesizes_only_the_latest_plan() {
    let mut r = RoomRun::new().await;
    let first = r
        .send("设计首页，先做文案和界面，最后审核", vec![], None)
        .await;
    let mut proposal = plan_for(&r.team.snapshot(None).await.unwrap());
    proposal["synthesize"] = json!(true);
    r.plan(&first).await.send(proposal.clone());
    let a = r.next().await;
    let b = r.next().await;
    let (keep, old) = if a.data["jobId"] == "copy" {
        (a, b)
    } else {
        (b, a)
    };
    assert_eq!(keep.data["jobId"], "copy");
    assert_eq!(old.data["jobId"], "ui");
    let second = r
        .send("首页改蓝，保留文案，另外整理清单", vec![], None)
        .await;
    let update = r.plan(&second).await;
    assert!(update.data["publicHistory"].to_string().contains(&first));
    proposal["taskId"] = json!(first);
    proposal["baseVersion"] = json!(1);
    proposal["jobs"][1]["goal"] = json!("首页用蓝色");
    let separate = json!({"mode":"dispatch","title":"清单","reason":"单独交付","leaderId":r.room.leader_id,"jobs":[
        {"id":"list","memberId":r.room.member_ids[1],"goal":"整理清单","acceptance":"有清单","proof":"text","dependsOn":[]}
    ]});
    update.send(json!({"mode":"bundle","actions":[proposal,separate]}));
    let revision = timeout(Duration::from_secs(20), async {
        loop {
            let s = r.team.snapshot(None).await.unwrap();
            if s.turn(&second).unwrap().plan_revision == 2 {
                break s;
            }
            tokio::time::sleep(Duration::from_millis(25)).await;
        }
    })
    .await
    .unwrap();
    assert_eq!(revision.turn(&first).unwrap().jobs[1].status, "superseded");
    assert_eq!(revision.turn(&second).unwrap().jobs[0].status, "inherited");
    let _=old.answer.send(json!({"jobId":"ui","summary":"已经废弃的白色","completed":true,"blocker":"","evidence":[]}));
    drop(old.finish);
    let mut jobs = HashSet::new();
    for _ in 0..2 {
        let frame = r.next().await;
        let step = frame.data["jobId"].as_str().unwrap().to_owned();
        assert!(jobs.insert(step.clone()));
        match step.as_str() {
            "ui" => {
                assert_eq!(frame.data["goal"], "首页用蓝色");
                assert_eq!(frame.data["planVersion"], 2);
                frame.done("首页使用蓝色");
            }
            "list" => frame.done("清单已整理"),
            _ => panic!("不应重复派发或提前验收 {step}"),
        }
    }
    keep.done("文案已整理");
    let review = r.next().await;
    assert_eq!(review.data["jobId"], "review");
    let basis = review.data["handoff"].to_string();
    assert!(
        basis.contains("首页使用蓝色")
            && basis.contains("文案已整理")
            && !basis.contains("已经废弃的白色")
    );
    review.done("审核通过");
    let summary = r.next().await;
    assert!(summary.data["reports"].is_array() && !summary.has_tools);
    assert_eq!(summary.data["version"], 2);
    assert_eq!(summary.data["taskId"], first);
    assert_eq!(
        r.team
            .snapshot(None)
            .await
            .unwrap()
            .turn(&second)
            .unwrap()
            .status,
        "summarizing"
    );
    r.team.wake_for_test(&second).await;
    tokio::time::sleep(Duration::from_millis(50)).await;
    assert_eq!(
        r.team
            .snapshot(None)
            .await
            .unwrap()
            .turn(&second)
            .unwrap()
            .status,
        "summarizing"
    );
    summary.send(json!({"summary":"蓝色首页和文案已核实。"}));
    let end = terminal(&r.team, &second).await;
    assert_eq!(end.status, "done");
    assert!(end.jobs.iter().all(|j| j.run_ids.len() == 1));
    let snapshot = r.team.snapshot(None).await.unwrap();
    let tasks: HashSet<_> = snapshot
        .turns
        .iter()
        .filter_map(|t| t.task_id.clone())
        .collect();
    assert_eq!(tasks.len(), 2);
    assert!(
        snapshot
            .messages
            .iter()
            .all(|m| !m.body.contains("已经废弃的白色"))
    );
    assert_eq!(
        snapshot
            .messages
            .iter()
            .filter(|m| m.body == "蓝色首页和文案已核实。")
            .count(),
        1
    );
    assert_eq!(end.usage.iter().filter(|u| u.phase == "summary").count(), 1);
    eprintln!("revision {first} -> {second} tasks=2 reviewAfterHandoff=1 summary=1 lateResults=0");
    next_day::after_revision(&mut r, &first, &second).await;
    r.stop().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
#[ignore = "bundled agent + isolated loopback model"]
async fn team_dynamic_help_and_review_use_real_scoped_requests_without_duplicate_tasks() {
    let mut r = RoomRun::new().await;
    let lead = r.room.leader_id.clone();
    let author = r.room.member_ids[1].clone();
    let checker = r.room.member_ids[2].clone();
    let first = r.send("整理首页文案并由同事复核", vec![], None).await;
    r.plan(&first).await.send(json!({"mode":"dispatch","leaderId":lead,"title":"文案与审核","reason":"交付后复核","jobs":[
        {"id":"author","memberId":author,"goal":"整理首页文案","acceptance":"有日期","proof":"text","dependsOn":[]},
        {"id":"check","memberId":checker,"goal":"核实日期","acceptance":"格式明确","proof":"text","dependsOn":["author"]}
    ]}));
    let writing = r.next().await;
    assert_eq!(writing.data["jobId"], "author");
    writing.ask("请核实发布月份", json!({"kind":"help","memberId":lead}));
    let help = r.next().await;
    assert_eq!(help.data["myMemberId"], lead);
    assert_eq!(help.data["supportOnly"], true);
    assert_eq!(help.data["planVersion"], 2);
    help.done("发布月份是三月");
    let drafting = r.next().await;
    assert_eq!(drafting.data["jobId"], "author");
    assert!(drafting.data["handoff"].to_string().contains("三月"));
    drafting.done("三月上线");
    let check = r.next().await;
    assert_eq!(check.data["jobId"], "check");
    assert!(check.data["handoff"].to_string().contains("三月上线"));
    check.ask(
        "需要同时注明年份",
        json!({"kind":"rework","jobId":"author"}),
    );
    let revised = r.next().await;
    assert_eq!(revised.data["jobId"], "author");
    assert_eq!(revised.data["planVersion"], 3);
    assert!(
        revised.data["collaboration"]
            .to_string()
            .contains("同时注明年份")
    );
    revised.done("2027 年三月上线");
    let last = r.next().await;
    assert_eq!(last.data["jobId"], "check");
    assert!(last.data["handoff"].to_string().contains("2027 年三月上线"));
    last.done("首页文案已复核，日期是 2027 年三月。");
    let completed = terminal(&r.team, &first).await;
    assert_eq!(completed.status, "done");
    assert_eq!(
        completed
            .jobs
            .iter()
            .map(|j| j.run_ids.len())
            .collect::<Vec<_>>(),
        [3, 2, 1]
    );
    assert_eq!(completed.exchanges.len(), 2);
    assert_eq!(completed.plan_revision, 3);
    let snapshot = r.team.snapshot(None).await.unwrap();
    assert_eq!(snapshot.turns.len(), 1);
    assert_eq!(snapshot.notes.len(), 1);
    assert_eq!(snapshot.messages.len(), 2);
    assert_eq!(
        snapshot.messages[1].body,
        "首页文案已复核，日期是 2027 年三月。"
    );
    eprintln!(
        "task={first} requiredSteps=3 help=1 rework=1 revisions=3 workRequests=6 memberReplies=1"
    );
    r.stop().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
#[ignore = "bundled agent + isolated loopback model"]
async fn team_five_speakers_survive_a_concurrent_refresh_and_interleaved_receipts() {
    let mut r = RoomRun::new().await;
    let state = r.team.snapshot(None).await.unwrap();
    let mut room = r.room.clone();
    for name in ["许林", "陈星"] {
        let mut member = state.members[1].clone();
        member.id = id();
        member.name = name.into();
        member.position = name.into();
        room.member_ids.push(member.id.clone());
        r.team
            .change(TeamAction::SaveMember { member })
            .await
            .unwrap();
    }
    r.room = r
        .team
        .change(TeamAction::SaveRoom { room })
        .await
        .unwrap()
        .rooms[0]
        .clone();
    let members = r.room.member_ids.clone();
    assert_eq!(members.len(), 5);
    let start = r.send("每个人用一句话说一下建议", vec![], None).await;
    r.plan(&start)
        .await
        .send(json!({"mode":"reply","memberIds":members}));
    let mut concurrent = Vec::new();
    for _ in 0..4 {
        concurrent.push(r.next().await);
    }
    assert!(r.inbox.is_empty());
    let mut finish = vec![];
    for reply in concurrent.drain(0..2) {
        reply.answer.send(json!("先确认内容。")).unwrap();
        finish.push(reply.finish);
    }
    timeout(Duration::from_secs(5), async {
        loop {
            let pending = r.team.snapshot(None).await.unwrap();
            assert_eq!(pending.messages.len(), 1);
            if pending.messages[0].receipts.len() == 2 {
                break;
            }
            tokio::time::sleep(Duration::from_millis(25)).await;
        }
    })
    .await
    .expect("两名成员首段抵达后应先显示部分已读");
    r.team
        .contend_for_test(&start, || {
            for end in finish {
                end.send(Ok(())).unwrap();
            }
        })
        .await;
    let first = timeout(Duration::from_secs(5), r.team.snapshot(None))
        .await
        .expect("两个成员返回后群快照被调度锁阻塞")
        .unwrap();
    assert!(first.turn(&start).unwrap().task_id.is_none());
    let next = timeout(Duration::from_secs(10), r.next())
        .await
        .expect("第五人无法派发");
    let partial = timeout(Duration::from_secs(5), async {
        loop {
            let data = r.team.snapshot(None).await.unwrap();
            if data
                .messages
                .iter()
                .any(|m| m.id == start && m.receipts.len() == 2)
                && data.messages.iter().filter(|m| m.author.is_some()).count() == 2
            {
                break data;
            }
            tokio::time::sleep(Duration::from_millis(30)).await;
        }
    })
    .await
    .expect("两人的有效回执未及时发布");
    assert_eq!(
        partial
            .messages
            .iter()
            .filter(|m| m.author.is_some())
            .count(),
        2
    );
    concurrent.push(next);
    for reply in concurrent {
        reply.send(json!("再检查可访问性。"));
    }
    assert_eq!(terminal(&r.team, &start).await.status, "done");
    let state = r.team.snapshot(None).await.unwrap();
    let source = state.messages.iter().find(|m| m.id == start).unwrap();
    assert_eq!(source.receipts.len(), 5);
    assert_eq!(state.messages.len(), 6);
    let readers = source
        .receipts
        .iter()
        .map(|r| &r.member_id)
        .collect::<std::collections::HashSet<_>>();
    assert_eq!(
        readers,
        members.iter().collect::<std::collections::HashSet<_>>()
    );
    eprintln!("A14 {start} simultaneous=4 waiting=1 receipts=0,2,5 replies=5 plans=0");
    timeout(Duration::from_secs(5), r.stop())
        .await
        .expect("争用解除后未退出");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
#[ignore = "bundled agent + isolated loopback model"]
async fn team_document_is_a_message_attachment_and_can_be_forwarded_after_restart() {
    use base64::{Engine as _, engine::general_purpose::STANDARD};
    let mut r = RoomRun::new().await;
    let lead = r.room.leader_id.clone();
    let id = r.send("请给我首版需求文档", vec![], None).await;
    r.plan(&id).await.send(json!({"mode":"dispatch","leaderId":lead,"title":"首版需求","reason":"正式交付","jobs":[
        {"id":"prd","memberId":lead,"goal":"撰写需求文档","acceptance":"完整文档","proof":"markdown","dependsOn":[]}
    ]}));
    let md = "# 需求 v1.0\n\n正文\n\n- PostgreSQL\n";
    let frame = r.next().await;
    assert_eq!(frame.data["proof"], "markdown");
    frame.done(md);
    let done = terminal(&r.team, &id).await;
    assert_eq!(done.status, "done");
    assert_eq!(done.planner_id.as_ref(), Some(&lead));
    let state = r.team.snapshot(None).await.unwrap();
    assert_eq!(state.files.len(), 1);
    let f = &state.files[0];
    assert_eq!(f.name, "需求 v1.0.md");
    assert_eq!(f.source, TeamFileSource::Artifact);
    assert_eq!(f.preview, TeamFilePreview::Text);
    assert_eq!(
        f.artifact.as_ref().unwrap().conversation_id,
        done.jobs[0].run_ids[0]
    );
    let reply = state.messages.last().unwrap();
    assert_eq!(reply.file_ids, [f.id.clone()]);
    assert!(!reply.body.contains(md));
    r.reopen_tomorrow().await;
    let read = r
        .team
        .file(TeamFileRequest {
            room_id: r.room.id.clone(),
            generation: r.room.generation,
            action: TeamFileAction::Read {
                file_id: f.id.clone(),
                offset: 0,
            },
        })
        .await
        .unwrap();
    let TeamFileResult::Bytes {
        data_base64,
        done: true,
        ..
    } = read
    else {
        panic!("未读到完整文档")
    };
    assert_eq!(STANDARD.decode(data_base64).unwrap(), md.as_bytes());
    let resend = r.send("把原来的 Markdown 文件再发一遍", vec![], None).await;
    let plan = r.plan(&resend).await;
    assert!(plan.data["publicHistory"].to_string().contains(&f.id));
    plan.send(json!({"mode":"reply","memberIds":[lead],"fileId":f.id}));
    let member = r.next().await;
    assert_eq!(member.data["forwardFileId"], f.id);
    assert!(!member.has_tools);
    member.send(json!("原稿在这里。"));
    let turn = terminal(&r.team, &resend).await;
    assert_eq!(turn.status, "done");
    assert!(turn.task_id.is_none());
    let after = r.team.snapshot(None).await.unwrap();
    assert_eq!(after.files.len(), 1);
    assert_eq!(after.messages.last().unwrap().file_ids, reply.file_ids);
    let mut different = turn.clone();
    different.generation += 1;
    assert!(after.forwarded_file(&different).is_err());
    let mut missing = turn.clone();
    missing.context_ids.clear();
    assert!(after.forwarded_file(&missing).is_err());
    r.stop().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
#[ignore = "bundled agent + isolated loopback model"]
async fn team_handoff_releases_the_waiter_and_resumes_once_from_a_confirmed_peer() {
    let mut r = RoomRun::new().await;
    let first = r
        .send("首页文案和页面分开做，接好以后告诉我", vec![], None)
        .await;
    let lead = r.room.leader_id.clone();
    let author = r.room.member_ids[1].clone();
    let ui = r.room.member_ids[2].clone();
    r.plan(&first).await.send(json!({"mode":"dispatch","leaderId":lead,"title":"首页","reason":"文案与页面并行","jobs":[
        {"id":"copy","memberId":author,"goal":"整理首页文案","acceptance":"注明月份","proof":"text","dependsOn":[]},
        {"id":"ui","memberId":ui,"goal":"核对页面文案","acceptance":"页面和文案一致","proof":"text","dependsOn":[]}
    ]}));
    let a = r.next().await;
    let b = r.next().await;
    let (writing, waiting) = if a.data["jobId"] == "copy" {
        (a, b)
    } else {
        (b, a)
    };
    assert_eq!(waiting.data["jobId"], "ui");
    assert_eq!(waiting.data["liveProjectView"], false);
    assert!(waiting.data["handoff"].as_array().unwrap().is_empty());
    waiting.ask(
        "还缺文案定稿",
        json!({"kind":"awaitHandoff","jobId":"copy"}),
    );
    let paused = timeout(Duration::from_secs(20), async {
        loop {
            let state = r.team.snapshot(None).await.unwrap();
            if state.turn(&first).unwrap().plan_revision == 2 {
                break state;
            }
            tokio::time::sleep(Duration::from_millis(25)).await;
        }
    })
    .await
    .unwrap();
    let jobs = &paused.turn(&first).unwrap().jobs;
    assert_eq!(jobs.len(), 2);
    assert_eq!(jobs[1].status, "queued");
    assert_eq!(jobs[1].depends_on, ["copy"]);
    assert_eq!(jobs[1].run_ids.len(), 1);
    assert!(r.inbox.try_recv().is_err());
    writing.done("四月上线");
    let resumed = r.next().await;
    assert_eq!(resumed.data["myMemberId"], ui);
    assert_eq!(resumed.data["jobId"], "ui");
    assert_eq!(resumed.data["planVersion"], 2);
    assert_eq!(resumed.data["handoff"][0]["report"], "四月上线");
    resumed.done("页面和四月文案一致");
    let end = terminal(&r.team, &first).await;
    assert_eq!(end.status, "done");
    assert_eq!(end.jobs[0].run_ids.len(), 1);
    assert_eq!(end.jobs[1].run_ids.len(), 2);
    assert_eq!(end.usage.iter().filter(|u| u.phase == "work").count(), 3);
    let state = r.team.snapshot(None).await.unwrap();
    assert_eq!(state.turns.len(), 1);
    assert_eq!(state.messages.len(), 2);
    assert_eq!(state.messages[1].body, "页面和四月文案一致");
    r.stop().await;
}
