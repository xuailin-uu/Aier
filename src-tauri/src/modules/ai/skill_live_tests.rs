use super::*;

const ORIGINAL: &str =
    "ego-browser这个skill给我安装一下然后测试调用一下浏览推特，这是因为我安装在别的地方，";

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "requires an explicitly authorized test model and Windows Ego Lite or an isolated user profile"]
async fn live_skill_acceptance() {
    assert_eq!(
        std::env::var("TOOLBOX_SWE_TEST_KIND").as_deref(),
        Ok("isolated-live")
    );
    let name = std::env::var("TOOLBOX_SKILL_CASE").expect("skill name");
    assert!(name.bytes().all(|c| c.is_ascii_lowercase() || c == b'-'));
    let browser = name == "ego-browser";
    let home = std::env::home_dir().unwrap();
    let source = std::env::var("TOOLBOX_SKILL_SOURCE").unwrap_or_default();
    let verify_existing = browser && std::env::var_os("TOOLBOX_SKILL_VERIFY_EXISTING").is_some();
    if !browser {
        assert!(home.starts_with(std::env::temp_dir()) && home.join(".skill-qa").is_file());
        assert!(!home.join(".agents/skills").join(&name).exists());
    }
    let key = zeroize::Zeroizing::new(std::env::var("OPENAI_API_KEY").unwrap());
    let (_root, chat, ai, model, _) = project_model_fixture(
        &std::env::var("OPENAI_BASE_URL").unwrap(),
        &key,
        &std::env::var("MODEL").unwrap(),
        AiApiFormat::ChatCompletions,
        Arc::new(crate::infrastructure::protection::UserDataProtector),
        65536,
        4096,
    )
    .await;
    let conv = conversation(&chat, true, &model.id).await;
    let prompt = if verify_existing {
        let source = if std::env::var("TOOLBOX_SKILL_VERIFY_EXISTING").as_deref() == Ok("local") {
            home.join(".agents")
                .join("skills")
                .join("ego-browser")
                .display()
                .to_string()
        } else {
            "citrolabs/ego-lite".into()
        };
        format!(
            "验证已有安装的幂等行为：请实际调用 skills.install，以 {source} 为 source，将 ego-browser 安装到当前用户的桌面 Agent 共享技能目录，核对已安装回执，再激活并报告。"
        )
    } else if browser {
        ORIGINAL.into()
    } else {
        format!(
            "请远程搜索 {name} 这个 skill，在搜索结果中核对 {source} 来源，再为当前桌面 Agent 全局安装并激活它。只需验证技能可用并报告修订，无需执行技能正文里的任务。"
        )
    };
    let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel();
    let channel = Channel::new(move |body| {
        if let tauri::ipc::InvokeResponseBody::Json(raw) = body {
            let event: Value = serde_json::from_str(&raw).unwrap();
            let batch = &event["payload"]["batch"];
            if event["payload"]["type"] == "questionPanel" && batch.is_object() {
                let _ = tx.send(batch.clone());
            }
        }
        Ok(())
    });
    let task = chat
        .start_generation(ai, None, request(&conv.id, &prompt), channel)
        .await
        .unwrap();
    let outcome = tokio::time::timeout(Duration::from_secs(360), async {
        loop {
            tokio::select! {
                Some(batch) = rx.recv() => {
                    let title = batch["questions"][0]["question"].as_str().unwrap();
                    let details = batch["commandDetails"].as_str().unwrap_or("");
                    let origin = details.lines().find_map(|line| line.strip_prefix("来源：")).unwrap_or("");
                    let repo = origin.trim_start_matches("https://github.com/").split('@').next().unwrap_or("");
                    let allow = if browser {
                        ["x.com", "twitter.com", "www.x.com", "www.twitter.com"].iter().any(|host|
                            title == format!("允许使用 ego-browser 浏览 {host} 吗？"))
                    } else {
                        title == format!("允许安装 Skill「{name}」吗？") && details.contains("范围：当前用户")
                            && details.contains(&home.display().to_string()) && repo.eq_ignore_ascii_case(&source)
                    };
                    println!("CONFIRM {title} source={repo} approved={allow}");
                    chat.control_agent(ControlAgentRequest { conversation_id:conv.id.clone(),task_id:task.task_id.clone(),
                        action: AgentAction::AnswerQuestion { id:batch["id"].as_str().unwrap().into(),index:0,
                        answer:crate::modules::ai::agent_questions::AgentQuestionAnswer::Choice(if allow {0} else {1}) }
                    }).await.unwrap();
                }
                _ = tokio::time::sleep(Duration::from_millis(400)) => {
                    let message = chat.message(&task.assistant_message_id).await.unwrap();
                    if message.status != AiChatMessageStatus::Streaming { break message; }
                }
            }
        }
    }).await;
    chat.shutdown();
    chat.wait_for_shutdown().await;
    let msg = outcome.expect("live task timed out");
    let mut actions = Vec::new();
    let mut found = false;
    for tool in &msg.tool_calls {
        let args = serde_json::from_str::<Value>(&tool.arguments).unwrap_or(Value::Null);
        let req = &args["request"];
        let action = req["action"].as_str().unwrap_or(&tool.name);
        println!("CALL {} {} {:?}", tool.name, action, tool.status);
        assert_ne!(tool.name, "execute", "unexpected shell fallback");
        if tool.name != "skills" {
            continue;
        }
        let output = tool.output.as_deref().unwrap_or("");
        assert_eq!(
            tool.status,
            AgentToolStatus::Completed,
            "{name} {action}: {}",
            output.chars().take(700).collect::<String>()
        );
        let result: Value = serde_json::from_str(output).unwrap_or(Value::Null);
        match action {
            "search" if req["remote"] == true => {
                found |= result["remote"]["items"].as_array().is_some_and(|rows| {
                    rows.iter()
                        .any(|item| item["name"] == name && item["source"] == source)
                });
            }
            "install" => {
                assert_eq!(req["scope"], "user");
                if browser {
                    assert_eq!(result["alreadyInstalled"], true);
                    assert_eq!(result["registered"]["hashVerified"], true);
                } else {
                    assert_eq!(
                        result["previewMatches"], true,
                        "install verification missing"
                    );
                }
                assert!(
                    result["targets"]
                        .as_array()
                        .unwrap()
                        .iter()
                        .all(|row| row["success"] == true)
                );
            }
            "activate" => assert!(output.contains(&format!("user/{name}"))),
            "browse" => {
                let page = &result["page"];
                let site = reqwest::Url::parse(page["url"].as_str().unwrap()).unwrap();
                assert!(matches!(
                    site.host_str(),
                    Some("x.com" | "twitter.com" | "www.x.com" | "www.twitter.com")
                ));
                assert!(
                    page["text"].as_str().is_some_and(|s| !s.trim().is_empty()),
                    "page still empty"
                );
                println!("OBSERVED {} {}", site, page["title"]);
            }
            _ => {}
        }
        if action != "search" || req["remote"] == true {
            actions.push(action.to_owned());
        }
    }
    assert_eq!(
        msg.status,
        AiChatMessageStatus::Completed,
        "{:?}",
        msg.agent_failure_code
    );
    let pinned: bool = sqlx::query_scalar(
        "SELECT EXISTS(SELECT 1 FROM ai_agent_operations WHERE task_id=? AND name='skills.activation'
            AND json_extract(receipt,'$[1]')=0
            AND json_extract(json_extract(receipt,'$[0]'),'$.record.id')=?
            AND length(json_extract(json_extract(receipt,'$[0]'),'$.record.contentHash'))=64)"
    ).bind(&task.task_id).bind(format!("user/{name}")).fetch_one(chat.pool().unwrap()).await.unwrap();
    assert!(pinned, "expected a verified skill activation receipt");
    if verify_existing {
        assert!(actions.contains(&"install".into()));
    } else if browser {
        assert!(actions.contains(&"browse".into()));
    } else {
        assert!(found && actions.contains(&"install".into()));
        assert!(
            home.join(".agents/skills")
                .join(&name)
                .join("SKILL.md")
                .is_file()
        );
    }
}
