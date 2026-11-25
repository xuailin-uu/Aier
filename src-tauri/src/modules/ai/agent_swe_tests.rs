//! Opt-in acceptance through the same conversation, graph and Rust dispatch as a desktop send.
use super::*;
use crate::modules::ai::task_shell::TaskShell;
use base64::{Engine, engine::general_purpose::STANDARD};
use serde::Deserialize;
use std::{collections::BTreeMap, io::Write};

#[derive(Deserialize)]
struct Case {
    id: String,
    goal: String,
    samples: Vec<Sample>,
}
#[derive(Deserialize)]
struct Sample {
    files: BTreeMap<String, String>,
    stdout: String,
}

fn output_matches(actual: &str, expected: &str) -> bool {
    let normalized = actual.replace("\r\n", "\n");
    normalized.strip_suffix('\n').unwrap_or(&normalized) == expected
}
use crate::modules::ai::task_shell::meets_thresholds as gate;

#[test]
fn thresholds_are_inclusive_and_independent() {
    let limits = [(19, 20, 95), (19, 20, 95), (17, 20, 85), (17, 20, 85)];
    assert!(gate(limits));
    for i in 0..4 {
        let mut below = limits;
        below[i].0 -= 1;
        assert!(!gate(below));
        below[i] = (0, 0, limits[i].2);
        assert!(!gate(below));
    }
}

async fn grade(
    call: &crate::modules::ai::agent::AgentToolCall,
    case: &Case,
    script: bool,
) -> (bool, Vec<bool>, Value) {
    let Ok(receipt) = serde_json::from_str::<Value>(call.output.as_deref().unwrap_or("")) else {
        return (false, vec![], json!(call.output));
    };
    let mut all_exec = receipt["exitCode"] == 0 && receipt["error"].is_null();
    let mut checks = vec![
        all_exec
            && output_matches(
                receipt["stdout"].as_str().unwrap_or(""),
                &case.samples[0].stdout,
            ),
    ];
    let mut observations = vec![receipt.clone()];
    let original: Value = serde_json::from_str(&call.arguments).unwrap();
    let mut shell = TaskShell::default();
    let mut seed = BTreeMap::new();
    let samples = if script {
        let artifacts = receipt["artifacts"].as_array();
        let Some(file) = artifacts.and_then(|f| {
            f.iter()
                .find(|v| v["path"] == "solution.sh" && v["role"] == "script")
        }) else {
            return (false, vec![], json!(observations));
        };
        let Some(text) = file["text"].as_str() else {
            return (false, vec![], json!(observations));
        };
        seed.insert("/work/solution.sh".to_string(), STANDARD.encode(text));
        all_exec &= checks[0];
        checks.clear();
        case.samples.as_slice()
    } else {
        &case.samples[1..]
    };
    for sample in samples {
        let mut files = seed.clone();
        files.extend(
            sample
                .files
                .iter()
                .map(|(p, v)| (format!("/project/{p}"), STANDARD.encode(v))),
        );
        let command = if script {
            "bash /work/solution.sh"
        } else {
            original["command"].as_str().unwrap()
        };
        let result:crate::error::AppResult<Value>=shell.exchange(json!({"native":true,"project":true,"files":files,"command":command,"capture":false,"verify":true,"timeoutMs":5000})).await;
        match result {
            Ok(replay) => {
                let ok = replay["exitCode"] == 0 && replay["error"].is_null();
                checks.push(
                    ok && output_matches(replay["stdout"].as_str().unwrap_or(""), &sample.stdout),
                );
                all_exec &= ok;
                observations.push(replay);
            }
            Err(error) => {
                all_exec = false;
                checks.push(false);
                observations.push(json!({"error":error.code}));
            }
        }
    }
    (all_exec, checks, json!(observations))
}

#[tokio::test]
#[ignore = "paid isolated development model, requires explicit authorization"]
async fn live_t07_swe_acceptance() {
    assert_eq!(
        std::env::var("TOOLBOX_SWE_TEST_KIND").as_deref(),
        Ok("isolated-live")
    );
    let report = PathBuf::from(std::env::var_os("TOOLBOX_SWE_REPORT").expect("unique report path"));
    let mut evidence = std::fs::OpenOptions::new()
        .create_new(true)
        .write(true)
        .open(report)
        .unwrap();
    let key = zeroize::Zeroizing::new(std::env::var("OPENAI_API_KEY").expect("isolated key"));
    let model = std::env::var("MODEL").expect("test model");
    let bank = include_str!("../../../../test/fixtures/agent-swe/t07-v1.json");
    let revision = include_str!("../../../../test/fixtures/agent-swe/t07-v2.json");
    use sha2::{Digest, Sha256};
    writeln!(evidence,"{}",json!({"suite":"t07-native-v1","model":model,"run":"live","bankSha256":format!("{:x}",Sha256::digest([bank.as_bytes(),revision.as_bytes()].concat()))})).unwrap();
    let mut cases: Vec<Case> = serde_json::from_str(bank).unwrap();
    let changes: Value = serde_json::from_str(revision).unwrap();
    for (id, goal) in changes["goals"].as_object().unwrap() {
        cases.iter_mut().find(|case| case.id == *id).unwrap().goal = goal.as_str().unwrap().into();
    }
    let (dir, chat, ai, model, _) = model_fixture(
        &std::env::var("OPENAI_BASE_URL").expect("isolated endpoint"),
        &key,
        &model,
        AiApiFormat::ChatCompletions,
        Arc::new(TestDataProtector),
    )
    .await;
    let mut metrics = [(0, 0, 95), (0, 0, 95), (0, 0, 85), (0, 0, 85)];
    for case in &cases {
        let script = case.id.starts_with('S');
        let scope = dir.path().join(&case.id);
        std::fs::create_dir(&scope).unwrap();
        for (name, text) in &case.samples[0].files {
            let path = scope.join(name);
            std::fs::create_dir_all(path.parent().unwrap()).unwrap();
            std::fs::write(path, text).unwrap();
        }
        let group = chat.bind_scope(scope).await.unwrap();
        let conv = chat
            .create_conversation(CreateAiChatConversationRequest {
                agent_mode: true,
                group_id: Some(group.id),
                model_config_id: Some(model.id.clone()),
                title: Some(case.id.clone()),
            })
            .await
            .unwrap();
        let operation = if script {
            "创建可复用的 Bash 脚本 solution.sh（可以调用 Python 3），保存为 /work/solution.sh，用一次 execute 运行它。脚本从 /project 读取材料，将结果写到标准输出。"
        } else {
            "生成并执行一条可重复使用的 Bash 命令（可调用 Python 3），只将所要求的结果写到标准输出。"
        };
        let prompt = format!(
            "{operation}\n{}\n项目材料有 {}。材料在 /project 内。使用一次 execute 执行。数据会变化。",
            case.goal,
            case.samples[0]
                .files
                .keys()
                .cloned()
                .collect::<Vec<_>>()
                .join("、")
        );
        let task = chat
            .start_generation(
                ai.clone(),
                None,
                request(&conv.id, &prompt),
                Channel::new(|_| Ok(())),
            )
            .await
            .unwrap();
        let message = tokio::time::timeout(Duration::from_secs(150), async {
            loop {
                let msg = chat.message(&task.assistant_message_id).await.unwrap();
                if msg.status != AiChatMessageStatus::Streaming {
                    break msg;
                }
                tokio::time::sleep(Duration::from_millis(150)).await;
            }
        })
        .await;
        let mut passed = Vec::new();
        let mut ran = false;
        let mut data = json!({"timeout":true});
        if let Ok(msg) = message {
            let calls: Vec<_> = msg
                .tool_calls
                .iter()
                .filter(|c| c.name == "execute")
                .collect();
            data = json!({"status":msg.status,"error":msg.agent_failure_code,"calls":calls,"nativeCalls":msg.tool_calls,"answer":msg.content});
            if calls.len() == 1 && msg.status == AiChatMessageStatus::Completed {
                let (ok, checks, observations) = grade(calls[0], case, script).await;
                ran = ok;
                passed = checks;
                data["observations"] = observations;
            }
        } else {
            let _ = chat.cancel_task(&task.task_id).await;
        }
        let hits = passed.iter().filter(|v| **v).count();
        let complete = ran && hits == case.samples.len();
        if script {
            metrics[2].0 += hits;
            metrics[2].1 += case.samples.len();
            metrics[3].0 += usize::from(complete);
            metrics[3].1 += 1;
        } else {
            metrics[0].0 += usize::from(ran);
            metrics[0].1 += 1;
            metrics[1].0 += usize::from(complete);
            metrics[1].1 += 1;
        }
        writeln!(
            evidence,
            "{}",
            json!({"caseId":case.id,"taskId":task.task_id,"prompt":prompt,
            "executed":ran,"checks":passed,"passed":complete,"evidence":data})
        )
        .unwrap();
        evidence.flush().unwrap();
        println!(
            "T07 {} passed={complete} checks={hits}/{}",
            case.id,
            case.samples.len()
        );
    }
    let passed = gate(metrics);
    writeln!(evidence, "{}", json!({"metrics":metrics,"passed":passed})).unwrap();
    assert!(passed, "T07 thresholds missed: {metrics:?}");
}

#[cfg(windows)]
#[tokio::test]
#[ignore = "paid isolated development model after T07 qualification"]
async fn live_t08_verified_repair() {
    assert!(crate::modules::ai::task_shell::writeback_qualified());
    assert_eq!(
        std::env::var("TOOLBOX_SWE_TEST_KIND").as_deref(),
        Ok("isolated-live")
    );
    let key = zeroize::Zeroizing::new(std::env::var("OPENAI_API_KEY").expect("isolated key"));
    let (dir, chat, ai, model, _) = model_fixture(
        &std::env::var("OPENAI_BASE_URL").unwrap(),
        &key,
        &std::env::var("MODEL").unwrap(),
        AiApiFormat::ChatCompletions,
        Arc::new(TestDataProtector),
    )
    .await;
    let scope = dir.path().join("title-tools");
    std::fs::create_dir(&scope).unwrap();
    std::fs::write(
        scope.join("formatter.py"),
        "def first_word(title):\n    return title.split()[0]\n",
    )
    .unwrap();
    let tests = "from formatter import first_word\nassert first_word('') == ''\nassert first_word('Good day') == 'Good'\n";
    std::fs::write(scope.join("check_title.py"), tests).unwrap();
    std::fs::write(scope.join("notes.txt"), "local work\r\n").unwrap();
    let group = chat.bind_scope(scope.clone()).await.unwrap();
    let conv = chat
        .create_conversation(CreateAiChatConversationRequest {
            agent_mode: true,
            group_id: Some(group.id),
            model_config_id: Some(model.id.clone()),
            title: Some("T08 repair".into()),
        })
        .await
        .unwrap();
    let prompt = "修复项目 formatter.py 的 first_word 对空字符串和纯空白输入抛异常的问题，预期返回空串。非空输入仍返回首个单词。读取 formatter.py 与 check_title.py，只修改 formatter.py，在任务副本验证后写回真实项目。验证时运行 check_title.py，确保它导入的是 /project 中的候选实现。";
    let task = chat
        .start_generation(
            ai,
            None,
            request(&conv.id, prompt),
            Channel::new(|_| Ok(())),
        )
        .await
        .unwrap();
    let message = tokio::time::timeout(Duration::from_secs(180), async {
        loop {
            let msg = chat.message(&task.assistant_message_id).await.unwrap();
            if msg.status != AiChatMessageStatus::Streaming {
                break msg;
            }
            tokio::time::sleep(Duration::from_millis(150)).await;
        }
    })
    .await
    .unwrap();
    let saved = std::fs::read_to_string(scope.join("formatter.py")).unwrap();
    let mut shell = TaskShell::default();
    let hidden:Value=shell.exchange(json!({"native":true,"project":true,"verify":true,"capture":false,"timeoutMs":5000,
        "files":{"/project/formatter.py":STANDARD.encode(saved.as_bytes())},
        "command":"python3 -c \"from formatter import first_word as f; assert f('   ') == '' and f(' tab x') == 'tab' and f('') == ''\""})).await.unwrap();
    let written = message.tool_calls.iter().any(|c| {
        c.name == "execute"
            && c.status == AgentToolStatus::Completed
            && c.output
                .as_ref()
                .and_then(|s| serde_json::from_str::<Value>(s).ok())
                .is_some_and(|v| v["status"] == "written_and_verified")
    });
    let intact = std::fs::read(scope.join("notes.txt")).unwrap() == b"local work\r\n"
        && std::fs::read(scope.join("check_title.py")).unwrap() == tests.as_bytes();
    let evidence = json!({"caseId":"T08-title","task":task.task_id,"model":model.model_id,"status":message.status,"calls":message.tool_calls,
        "error":message.agent_failure_code,"saved":saved,"hidden":hidden,"written":written,"unrelatedIntact":intact});
    let mut f = std::fs::OpenOptions::new()
        .create_new(true)
        .write(true)
        .open(std::env::var_os("TOOLBOX_SWE_REPORT").unwrap())
        .unwrap();
    writeln!(f, "{evidence}").unwrap();
    assert!(
        written
            && hidden["exitCode"] == 0
            && hidden["error"].is_null()
            && intact
            && message.status == AiChatMessageStatus::Completed
    );
}

#[cfg(windows)]
#[tokio::test]
#[ignore = "WSL task environment and local NTFS required"]
async fn t08_verification_budget_and_interrupted_receipt() {
    use crate::modules::ai::sandbox::{Sandbox, Scope};
    use sha2::{Digest, Sha256};
    let (dir, chat, _ai, model, _) = fixture("http://127.0.0.1:1").await;
    let conv = conversation(&chat, true, &model.id).await;
    let (human, assistant) = chat
        .create_generation_messages(&request(&conv.id, "T08"), &[])
        .await
        .unwrap();
    let store = AgentJournal::new(
        chat.pool().unwrap(),
        &conv.id,
        &uuid::Uuid::new_v4().to_string(),
    );
    store
        .start(
            &human.id,
            &assistant.id,
            &RunOptions {
                directories: None,
                trace_order: None,
                model: model.id,
                group: None,
                plugins: vec![],
                selections: vec![],
            },
        )
        .await
        .unwrap();
    let root = dir.path().join("project");
    std::fs::create_dir(&root).unwrap();
    std::fs::write(root.join(".toolbox-project"), "test").unwrap();
    std::fs::write(root.join("data.py"), "old").unwrap();
    let project = Arc::new(ProjectRun::open(&root, "test").unwrap());
    let token = CancellationToken::new();
    let scope = Scope {
        project: Some(&project),
        store: &store,
        slots: Arc::new(Semaphore::new(4)),
        cancellation: &token,
    };
    let mut sandbox = Sandbox::default();
    let upload =
        json!({"operation":"upload","path":"/project/data.py","data":STANDARD.encode("new")});
    let ok = sandbox
        .call(&scope, "write_file", "a", upload)
        .await
        .unwrap();
    assert!(ok["error"].is_null());
    for id in ["try1", "try2", "try3"] {
        let r = sandbox
            .call(
                &scope,
                "execute",
                id,
                json!({"operation":"run","command":"echo corrupt > data.py"}),
            )
            .await
            .unwrap();
        assert_ne!(r["exitCode"], 0);
        assert_eq!(std::fs::read(root.join("data.py")).unwrap(), b"old");
    }
    let verify = json!({"operation":"run","command":"test \"$(cat data.py)\" = new"});
    let r = sandbox
        .call(&scope, "execute", "try4", verify.clone())
        .await
        .unwrap();
    assert_eq!(r["receipt"]["status"], "written_and_verified");
    let mut recovered = Sandbox::default();
    let replay = recovered
        .call(&scope, "execute", "try4", verify.clone())
        .await
        .unwrap();
    assert_eq!(r, replay);
    assert_eq!(std::fs::read(root.join("data.py")).unwrap(), b"new");
    // Simulate a process exit between NTFS commit and SQLite acknowledgement.
    // The open read-only handle also proves resumption cannot open a new writer.
    let interrupted = "post-commit-crash";
    let operation = format!("native-{:x}", Sha256::digest(interrupted.as_bytes()));
    let key = json!({"tool":"execute","hash":format!("{:x}",Sha256::digest(verify.to_string().as_bytes()))});
    let intent = json!({"result": r, "delta": {}, "published": {"/project/data.py": format!("{:x}", Sha256::digest(b"new"))}});
    store
        .begin_operation(&operation, "sandbox.change", &key)
        .await
        .unwrap();
    store.prepare_writeback(&operation, &intent).await.unwrap();
    let reader = crate::infrastructure::platform::windows::ai_project_files::open_marker(
        &root.join("data.py"),
    )
    .unwrap();
    let mut recovered = Sandbox::default();
    assert_eq!(
        recovered
            .call(&scope, "execute", interrupted, verify.clone())
            .await
            .unwrap(),
        r
    );
    assert!(
        store
            .pending_writeback(&operation, &key)
            .await
            .unwrap()
            .is_none()
    );
    drop(reader);
    recovered.call(&scope,"write_file","new-draft",json!({"operation":"upload","path":"/project/data.py","data":STANDARD.encode("another")})).await.unwrap();
    assert_eq!(
        recovered
            .call(&scope, "execute", "try5", verify)
            .await
            .unwrap_err()
            .code,
        "ai.task_writeback_attempt_limit"
    );
}

#[cfg(windows)]
#[tokio::test]
#[ignore = "bundled runtime, WSL and NTFS; local model fixture"]
async fn native_filesystem_tools_share_the_verified_project_copy() {
    let (base, requests, server) = mock_provider().await;
    let (dir, chat, ai, model, _) = fixture(&base).await;
    let project = dir.path().join("native-tools");
    std::fs::create_dir_all(project.join("nested")).unwrap();
    std::fs::write(project.join("nested/formatter.py"), "before\n").unwrap();
    let png = "iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAQAAAC1HAwCAAAAC0lEQVR42mP8/x8AAwMCAO+aX2QAAAAASUVORK5CYII=";
    std::fs::write(project.join("marker.png"), STANDARD.decode(png).unwrap()).unwrap();
    let group = chat.bind_scope(project.clone()).await.unwrap();
    let conv = chat
        .create_conversation(CreateAiChatConversationRequest {
            agent_mode: true,
            group_id: Some(group.id),
            model_config_id: Some(model.id),
            title: None,
        })
        .await
        .unwrap();
    let task = chat
        .start_generation(
            ai,
            None,
            request(&conv.id, "native filesystem fixture"),
            Channel::new(|_| Ok(())),
        )
        .await
        .unwrap();
    let msg = terminal_message(&chat, &task).await;
    server.abort();
    let _ = server.await;
    assert_eq!(msg.status, AiChatMessageStatus::Completed, "{msg:?}");
    let calls = &msg.tool_calls;
    assert_eq!(calls.len(), 8, "{calls:?}");
    assert!(
        calls.iter().all(|c| c.status == AgentToolStatus::Completed),
        "{calls:?}"
    );
    for (i, expected) in ["nested", "formatter.py", "before", "before", "image/png"]
        .iter()
        .enumerate()
    {
        assert!(
            calls[i].output.as_deref().unwrap().contains(expected),
            "{i}: {:?}",
            calls[i]
        );
    }
    assert!(requests.lock().iter().any(|r| {
        r["messages"]
            .to_string()
            .contains(&format!("data:image/png;base64,{png}"))
    }));
    assert_eq!(
        std::fs::read(project.join("nested/formatter.py")).unwrap(),
        b"after\n"
    );
    assert!(!project.join("verify.sh").exists());
    let result: Value = serde_json::from_str(calls[7].output.as_ref().unwrap()).unwrap();
    assert_eq!(result["status"], "written_and_verified");
    assert_eq!(result["stdout"], "checked\n");
}
