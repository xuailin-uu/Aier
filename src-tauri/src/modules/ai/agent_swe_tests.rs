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
        matches!(
            c.name.as_str(),
            "write_file" | "edit_file" | "execute" | "run_script"
        ) && c.status == AgentToolStatus::Completed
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
async fn writeback_fixture() -> (tempfile::TempDir, Arc<ProjectRun>, AgentJournal) {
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
                knowledge: None,
                scheduled: None,
                runtime_parameters: None,
                steering_closed: false,
                command_permission: Default::default(),
                directories: None,
                trace_order: None,
                recover_tool_traces: false,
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
    (dir, project, store)
}
#[cfg(windows)]
#[tokio::test]
#[ignore = "WSL task environment and local NTFS required"]
async fn trusted_directory_organizes_replays_and_removes_binary_files() {
    use crate::modules::ai::sandbox::{Sandbox, Scope};
    let (dir, project, store) = writeback_fixture().await;
    let root = dir.path().join("project");
    let token = CancellationToken::new();
    let scope = Scope {
        project: Some(&project),
        store: &store,
        slots: Arc::new(Semaphore::new(4)),
        cancellation: &token,
    };
    let mut sandbox = Sandbox::default();
    // One successful shell call publishes its own structural changes. Exercise
    // real Python renames, including non-UTF-8 content, then replay the same ID.
    let media = vec![0xff; 48 * 1024];
    std::fs::write(root.join("photo.bin"), &media).unwrap();
    std::fs::write(root.join("notes.txt"), b"notes").unwrap();
    std::fs::write(root.join(".env"), b"example").unwrap();
    let large = vec![0x81; 512 * 1024];
    std::fs::write(root.join("large.bin"), &large).unwrap();
    let outside = dir.path().join("keep.txt");
    std::fs::write(&outside, b"unchanged").unwrap();
    let escape = json!({"operation":"run","command":r#"touch do-not-publish && printf '%s' '[{"operation":"move","from":"/project/large.bin","path":"/project/../keep.txt"}]' >/tmp/project-operations.json"#});
    assert!(
        sandbox
            .call(&scope, "execute", "out-of-scope", escape)
            .await
            .is_err()
    );
    assert!(!root.join("do-not-publish").exists());
    assert_eq!(std::fs::read(outside).unwrap(), b"unchanged");
    let organize = json!({"operation":"run","command":r#"python3 - <<'PYTHON'
from pathlib import Path
root = Path('/project')
for source in [p for p in root.iterdir() if p.is_file()]:
    target = root / 'all' / (source.suffix[1:] or '无扩展名') / source.name
    target.parent.mkdir(parents=True, exist_ok=True)
    source.rename(target)
(root / 'empty').mkdir()
import json
catalog=json.loads(Path('/inputs/project-files.json').read_text())
assert catalog['/project/large.bin']==524288
Path('/tmp/project-operations.json').write_text(json.dumps([{'operation':'move','from':'/project/large.bin','path':'/project/all/bin/large.bin'}]))
PYTHON"#});
    let first = sandbox
        .call(&scope, "execute", "organize", organize.clone())
        .await
        .unwrap();
    assert_eq!(
        first["receipt"]["status"], "written_and_verified",
        "{first}"
    );
    assert_eq!(
        first["receipt"]["operations"]
            .as_array()
            .unwrap()
            .iter()
            .filter(|op| op["operation"] == "move")
            .count(),
        5
    );
    assert_eq!(
        std::fs::read(root.join("all/bin/photo.bin")).unwrap(),
        media
    );
    assert!(root.join("all/无扩展名/.env").is_file() && root.join("empty").is_dir());
    assert!(!root.join("photo.bin").exists());
    let mut resumed = Sandbox::default();
    assert_eq!(
        resumed
            .call(&scope, "execute", "organize", organize)
            .await
            .unwrap(),
        first
    );
    assert!(!root.join("large.bin").exists());
    assert_eq!(
        std::fs::read(root.join("all/bin/large.bin")).unwrap(),
        large
    );
    let copy = json!({"operation":"run","command":r#"printf '%s' '[{"operation":"copy","from":"/project/all/bin/large.bin","path":"/project/large-copy.bin"}]' >/tmp/project-operations.json"#});
    let copied = resumed
        .call(&scope, "execute", "large-copy", copy)
        .await
        .unwrap();
    assert_eq!(copied["receipt"]["operations"][0]["operation"], "copy");
    assert_eq!(std::fs::read(root.join("large-copy.bin")).unwrap(), large);
    let cleanup = json!({"operation":"run","command":r#"mv all/py/data.py data.py && rm -r all empty && printf '%s' '[{"operation":"delete","path":"/project/all/bin/large.bin"},{"operation":"delete","path":"/project/large-copy.bin"}]' >/tmp/project-operations.json"#});
    let r = resumed
        .call(&scope, "execute", "remove", cleanup)
        .await
        .unwrap();
    assert_eq!(r["receipt"]["status"], "written_and_verified", "{r}");
    assert_eq!(std::fs::read(root.join("data.py")).unwrap(), b"old");
    assert!(!root.join("all").exists() && !root.join("empty").exists());
    let case_change = json!({"operation":"run","command":"mv data.py DATA.py"});
    let result = resumed
        .call(&scope, "execute", "case", case_change)
        .await
        .unwrap();
    assert_eq!(result["receipt"]["operations"][0]["operation"], "move");
    let names = std::fs::read_dir(&root)
        .unwrap()
        .map(|e| e.unwrap().file_name())
        .collect::<Vec<_>>();
    assert!(names.contains(&"DATA.py".into()) && !names.contains(&"data.py".into()));
}

#[cfg(windows)]
#[tokio::test]
async fn g09_pending_ntfs_writeback_preserves_external_edits_and_reuses_receipts() {
    use crate::modules::ai::sandbox::{Sandbox, Scope};
    use sha2::{Digest, Sha256};
    let digest = |bytes: &[u8]| format!("{:x}", Sha256::digest(bytes));
    for boundary in ["external-edit", "committed-no-receipt", "deferred-copy"] {
        let (dir, project, store) = writeback_fixture().await;
        let root = dir.path().join("project");
        let same_name = dir.path().join("data.py");
        let unrelated = root.join("notes.md");
        std::fs::write(&same_name, "another project").unwrap();
        std::fs::write(&unrelated, "uncommitted edit").unwrap();
        let target = root.join("data.py");
        let token = CancellationToken::new();
        let scope = Scope {
            project: Some(&project),
            store: &store,
            slots: Arc::new(Semaphore::new(4)),
            cancellation: &token,
        };
        let mut before = Sandbox::default();
        before
            .call(
                &scope,
                "read_file",
                "origin",
                json!({"operation":"download", "path":"/project/data.py"}),
            )
            .await
            .unwrap();
        let (path, prior, after, copy_from, delta) = if boundary == "deferred-copy" {
            (
                "/project/copy.py",
                None,
                json!({"file":digest(b"old")}),
                Some("/project/data.py"),
                json!({}),
            )
        } else {
            (
                "/project/data.py",
                Some(json!({"file":digest(b"old")})),
                json!({"file":digest(b"candidate")}),
                None,
                json!({"/project/data.py":STANDARD.encode(b"candidate")}),
            )
        };
        let args = json!({"operation":"run", "command":"true"});
        let key_id = format!("native-{}", digest(boundary.as_bytes()));
        let key = json!({"tool":"execute", "hash":digest(args.to_string().as_bytes())});
        assert!(
            store
                .begin_operation(&key_id, "sandbox.change", &key)
                .await
                .unwrap()
                .is_none()
        );
        let manifest = json!({"staging": false, "result":{"exitCode":0}, "delta":delta, "effects":[{
            "path":path, "before":prior, "after":after, "copiedFrom":copy_from
        }]});
        store.prepare_writeback(&key_id, &manifest).await.unwrap();
        match boundary {
            "external-edit" => std::fs::write(&target, "external author's bytes").unwrap(),
            "committed-no-receipt" => std::fs::write(&target, "candidate").unwrap(),
            _ => (),
        }
        let old_modified = std::fs::metadata(&target).unwrap().modified().unwrap();
        let mut fresh = Sandbox::default();
        let result = fresh.call(&scope, "execute", boundary, args.clone()).await;
        if boundary == "external-edit" {
            assert_eq!(result.unwrap_err().code, "ai.task_writeback_conflict");
            assert_eq!(std::fs::read(&target).unwrap(), b"external author's bytes");
            assert_eq!(
                store.pending_writeback(&key_id, &key).await.unwrap(),
                Some(manifest)
            );
        } else {
            assert_eq!(result.unwrap(), json!({"exitCode":0}));
            let mut replay = Sandbox::default();
            assert_eq!(
                replay
                    .call(&scope, "execute", boundary, args)
                    .await
                    .unwrap(),
                json!({"exitCode":0})
            );
            assert_eq!(store.operation_count("sandbox.change").await.unwrap(), 1);
            assert!(
                store
                    .pending_writeback(&key_id, &key)
                    .await
                    .unwrap()
                    .is_none()
            );
            if boundary == "deferred-copy" {
                assert_eq!(std::fs::read(root.join("copy.py")).unwrap(), b"old");
            } else {
                assert_eq!(std::fs::read(&target).unwrap(), b"candidate");
            }
        }
        assert_eq!(
            std::fs::metadata(&target).unwrap().modified().unwrap(),
            old_modified
        );
        assert_eq!(std::fs::read(&same_name).unwrap(), b"another project");
        assert_eq!(std::fs::read(&unrelated).unwrap(), b"uncommitted edit");
    }
}

#[cfg(windows)]
#[tokio::test]
#[ignore = "WSL task environment and local NTFS required"]
async fn trusted_directory_organizes_files_beyond_the_initial_snapshot() {
    use crate::modules::ai::sandbox::{Sandbox, Scope};
    let (_dir, project, store) = writeback_fixture().await;
    let root = project.directory();
    for i in 0..135 {
        std::fs::write(root.join(format!("{i}.txt")), i.to_string()).unwrap();
    }
    let token = CancellationToken::new();
    let scope = Scope {
        project: Some(&project),
        store: &store,
        slots: Arc::new(Semaphore::new(4)),
        cancellation: &token,
    };
    let command = r#"python3 - <<'PYTHON'
import json
from pathlib import Path
root = Path('/project')
dest = root / 'all' / 'txt'
dest.mkdir(parents=True)
for path in root.glob('*.txt'):
    path.rename(dest / path.name)
catalog = json.loads(Path('/inputs/project-files.json').read_text())
ops = [{'operation':'move','from':name,'path':str(dest / Path(name).name)}
       for name in catalog if name.endswith('.txt')]
assert ops
Path('/tmp/project-operations.json').write_text(json.dumps(ops))
PYTHON"#;
    let mut sandbox = Sandbox::default();
    let result = sandbox
        .call(
            &scope,
            "execute",
            "organize-many",
            json!({"operation":"run","command":command}),
        )
        .await
        .unwrap();
    assert_eq!(
        result["receipt"]["operations"]
            .as_array()
            .unwrap()
            .iter()
            .filter(|op| op["operation"] == "move")
            .count(),
        135,
        "{result}"
    );
    for i in 0..135 {
        assert!(!root.join(format!("{i}.txt")).exists());
        assert_eq!(
            std::fs::read_to_string(root.join(format!("all/txt/{i}.txt"))).unwrap(),
            i.to_string()
        );
    }
    // On-demand reads of small, deferred files after a move must survive journal replay.
    let deferred = sandbox
        .call(
            &scope,
            "execute",
            "catalog",
            json!({"operation":"run","command":"cat /inputs/project-files.json"}),
        )
        .await
        .unwrap();
    let listing = deferred["receipt"]["stdout"].as_str().unwrap();
    let catalog: std::collections::BTreeMap<String, u64> = serde_json::from_str(listing).unwrap();
    let name = catalog.keys().find(|k| k.ends_with(".txt")).unwrap();
    sandbox.materialize(&scope, name).await.unwrap();
    let mut resumed = Sandbox::default();
    let file = resumed
        .call(
            &scope,
            "read_file",
            "download",
            json!({"operation":"download","path":name}),
        )
        .await
        .unwrap();
    assert!(file["data"].is_string(), "{file}");
}

#[cfg(windows)]
#[tokio::test]
#[ignore = "WSL task environment and local NTFS required"]
async fn new_project_files_survive_setup_failures_and_can_start_a_web_app() {
    use crate::modules::ai::sandbox::{Sandbox, Scope};
    let (dir, project, store) = writeback_fixture().await;
    let root = dir.path().join("project");
    let scope = Scope {
        project: Some(&project),
        store: &store,
        slots: Arc::new(Semaphore::new(4)),
        cancellation: &CancellationToken::new(),
    };
    let mut sandbox = Sandbox::default();
    let page = json!({"operation":"upload","path":"/project/static/index.html","data":STANDARD.encode("blog ready")});
    let created = sandbox
        .call(&scope, "write_file", "page", page.clone())
        .await
        .unwrap();
    assert_eq!(created["receipt"]["status"], "written_and_verified");
    assert_eq!(
        std::fs::read(root.join("static/index.html")).unwrap(),
        b"blog ready"
    );
    let mut resumed = Sandbox::default();
    assert_eq!(
        resumed
            .call(&scope, "write_file", "page", page)
            .await
            .unwrap(),
        created
    );

    for i in 0..4 {
        let failed = resumed.call(&scope, "execute", &format!("setup-{i}"),
            json!({"operation":"run","command":"mkdir -p static/vendor && touch static/vendor/incomplete && exit 2"})).await.unwrap();
        assert_eq!(failed["exitCode"], 2);
    }
    assert!(!root.join("static/vendor").exists());
    assert_eq!(store.operation_count("sandbox.verify").await.unwrap(), 0);
    let check = r#"set -e
mkdir -p static/vendor
echo ready > static/vendor/asset.txt
python3 - <<'PY'
from http.server import SimpleHTTPRequestHandler, HTTPServer
from threading import Thread
from urllib.request import urlopen
with HTTPServer(('127.0.0.1', 0), SimpleHTTPRequestHandler) as server:
    handler = Thread(target=server.handle_request)
    handler.start()
    with urlopen(f'http://127.0.0.1:{server.server_port}/static/index.html', timeout=3) as r:
        assert r.status == 200 and r.read() == b'blog ready'
    handler.join()
PY"#;
    let result = resumed
        .call(
            &scope,
            "execute",
            "launch",
            json!({"operation":"run","command":check}),
        )
        .await
        .unwrap();
    assert_eq!(result["exitCode"], 0, "{result}");
    assert_eq!(result["receipt"]["status"], "written_and_verified");
    assert_eq!(
        std::fs::read(root.join("static/vendor/asset.txt")).unwrap(),
        b"ready\n"
    );

    let edited = resumed.call(&scope, "edit_file", "edit", json!({"operation":"upload","path":"/project/data.py","data":STANDARD.encode("print('edited')")})).await.unwrap();
    assert_eq!(edited["receipt"]["operations"][0]["operation"], "modify");
    assert_eq!(
        std::fs::read(root.join("data.py")).unwrap(),
        b"print('edited')"
    );
    std::fs::write(root.join("data.py"), "concurrent change").unwrap();
    let conflict = resumed.call(&scope, "edit_file", "stale", json!({"operation":"upload","path":"/project/data.py","data":STANDARD.encode("stale edit")})).await.unwrap_err();
    assert_eq!(conflict.code, "ai.task_writeback_conflict");
    assert_eq!(
        std::fs::read(root.join("data.py")).unwrap(),
        b"concurrent change"
    );
}

#[cfg(windows)]
#[tokio::test]
#[ignore = "WSL task environment and local NTFS required"]
async fn explicit_batch_keeps_both_candidates_until_a_successful_retry() {
    use crate::modules::ai::sandbox::{Sandbox, Scope};
    let (dir, project, store) = writeback_fixture().await;
    let root = dir.path().join("project");
    std::fs::create_dir(root.join("tests")).unwrap();
    std::fs::write(
        root.join("tests/late check.py"),
        "assert open('data.py').read() == 'updated'",
    )
    .unwrap();
    for n in 0..100 {
        std::fs::write(root.join(format!("zz-{n}.txt")), "").unwrap();
    }
    assert!(
        project
            .sandbox_snapshot()
            .unwrap()
            .catalog
            .contains_key("/project/tests/late check.py")
    );
    let token = CancellationToken::new();
    let scope = Scope {
        project: Some(&project),
        store: &store,
        slots: Arc::new(Semaphore::new(4)),
        cancellation: &token,
    };
    let mut sandbox = Sandbox::default();
    sandbox
        .call(
            &scope,
            "project_edit",
            "batch",
            json!({"operation":"beginEdit"}),
        )
        .await
        .unwrap();
    let nested = "backend/src/core/config.py";
    for (name, contents) in [("data.py", "updated"), (nested, "created")] {
        let path = format!("/project/{name}");
        // The desktop dispatch probes the backing file first on partial snapshots.
        sandbox.materialize(&scope, &path).await.unwrap();
        sandbox
            .call(
                &scope,
                "write_file",
                name,
                json!({
                    "operation":"upload","path":path,"data":STANDARD.encode(contents)
                }),
            )
            .await
            .unwrap();
    }
    let read = format!("test \"$(cat data.py)\" = updated && test \"$(cat {nested})\" = created");
    let timed = sandbox
        .call(
            &scope,
            "execute",
            "timed",
            json!({"operation":"run","command":"sleep 30","timeoutMs":100}),
        )
        .await
        .unwrap();
    assert_eq!(timed["receipt"]["error"], "ai.task_shell_timeout");
    for (tool, operation, command, success) in [
        ("execute", "run", read.clone(), true),
        (
            "project_edit",
            "verifyEdit",
            format!("{read} && exit 7"),
            false,
        ),
    ] {
        let call = json!({"operation":operation,"command":command});
        let record = sandbox.call(&scope, tool, operation, call).await.unwrap();
        assert_eq!(record["exitCode"] == 0, success);
        assert_eq!(std::fs::read(root.join("data.py")).unwrap(), b"old");
        assert!(!root.join("backend").exists());
    }
    let verify = json!({"operation":"verifyEdit","command":format!("{read} && python3 'tests/late check.py'")});
    let mut recovered = Sandbox::default();
    let result = recovered
        .call(&scope, "project_edit", "retry", verify.clone())
        .await
        .unwrap();
    assert_eq!(result["receipt"]["status"], "written_and_verified");
    assert_eq!(result["receipt"]["remainingAttempts"], 2);
    assert_eq!(std::fs::read(root.join("data.py")).unwrap(), b"updated");
    assert_eq!(std::fs::read(root.join(nested)).unwrap(), b"created");
    let replay = recovered
        .call(&scope, "project_edit", "retry", verify)
        .await
        .unwrap();
    assert_eq!(result, replay);
    assert_eq!(store.operation_count("sandbox.verify").await.unwrap(), 2);
}

#[cfg(windows)]
#[tokio::test]
#[ignore = "WSL task environment and local NTFS required"]
async fn legacy_staged_edits_keep_verification_budget_and_interrupted_receipt() {
    use crate::modules::ai::sandbox::{Sandbox, Scope};
    use sha2::{Digest, Sha256};
    let (dir, project, store) = writeback_fixture().await;
    let root = dir.path().join("project");
    let token = CancellationToken::new();
    let scope = Scope {
        project: Some(&project),
        store: &store,
        slots: Arc::new(Semaphore::new(4)),
        cancellation: &token,
    };
    let mut sandbox = Sandbox::default();
    // Earlier releases acknowledged uploads with only a task delta and no disk effects.
    async fn legacy_upload(store: &AgentJournal, id: &str, text: &str) {
        store
            .begin_operation(id, "sandbox.change", &json!({}))
            .await
            .unwrap();
        let record =
            json!({"result":{"error":null},"delta":{"/project/data.py":STANDARD.encode(text)}});
        store
            .finish_operation(id, &record.to_string(), false)
            .await
            .unwrap();
    }
    legacy_upload(&store, "old-edit", "new").await;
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
    legacy_upload(&store, "another-old-edit", "another").await;
    let mut recovered = Sandbox::default();
    assert_eq!(
        recovered
            .call(&scope, "execute", "try5", verify)
            .await
            .unwrap_err()
            .code,
        "ai.task_writeback_attempt_limit"
    );
    assert_eq!(store.operation_count("sandbox.verify").await.unwrap(), 4);
}

#[cfg(windows)]
#[tokio::test]
#[ignore = "bundled runtime, WSL and NTFS; local model fixture"]
async fn native_filesystem_tools_share_the_verified_project_copy() {
    let (base, requests, server) = mock_provider().await;
    let (dir, chat, ai, model, _) = fixture(&base).await;
    let mut config = model.config.clone();
    // This fixture scripts eight calls by counting visible tool replies.
    // Keep the transcript intact. Compaction has separate recovery tests.
    config.context_window = Some(131_072);
    config.capabilities.supports_vision = true;
    ai.update_model(crate::modules::ai::domain::UpdateAiModelRequest {
        id: model.id.clone(),
        api_key_id: None,
        provider_id: model.provider_id,
        model_id: model.model_id,
        display_name: model.display_name,
        icon: None,
        category: AiModelCategory::Multimodal,
        is_default: true,
        config,
    })
    .await
    .unwrap();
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
    for (i, expected) in [
        "nested",
        "formatter.py",
        "formatter.py",
        "before",
        "image/png",
    ]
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
        r["tools"].as_array().is_some_and(|tools| {
            ["search", "read", "edit", "write", "bash"]
                .iter()
                .all(|name| tools.iter().any(|t| t["function"]["name"] == *name))
        })
    }));
    assert!(requests.lock().iter().any(|r| {
        r["messages"]
            .to_string()
            .contains(&format!("data:image/png;base64,{png}"))
    }));
    assert_eq!(
        std::fs::read(project.join("nested/formatter.py")).unwrap(),
        b"after\n"
    );
    assert!(!project.join("verify.js").exists());
    let edited: Value = serde_json::from_str(calls[5].output.as_ref().unwrap()).unwrap();
    assert_eq!(edited["status"], "written_and_verified");
    let result: Value = serde_json::from_str(calls[7].output.as_ref().unwrap()).unwrap();
    assert_eq!(result["stdout"], "checked\n");
}

#[cfg(windows)]
#[tokio::test]
#[ignore = "uses a real WSL distribution and a mounted Windows drive"]
async fn windows_drive_lookup_reads_a_pdf_outside_the_selected_project() {
    use crate::modules::ai::sandbox::{Sandbox, Scope};
    let (dir, project, store) = writeback_fixture().await;
    let folder = dir.path().join("outside 文档");
    std::fs::create_dir(&folder).unwrap();
    let pdf = folder.join("statement.pdf");
    std::fs::write(&pdf, b"%PDF-1.4\nfixture\n%%EOF").unwrap();
    std::fs::write(dir.path().join("project/statement.pdf"), b"project").unwrap();
    let windows = pdf.to_str().unwrap().trim_start_matches(r"\\?\");
    let (drive, rest) = windows.split_once(":\\").unwrap();
    let mounted = format!(
        "/mnt/{}/{}",
        drive.to_ascii_lowercase(),
        rest.replace('\\', "/")
    );
    let scope = Scope {
        project: Some(&project),
        store: &store,
        slots: Arc::new(Semaphore::new(4)),
        cancellation: &CancellationToken::new(),
    };
    let mut sandbox = Sandbox::default();
    let project_hit = sandbox.call(&scope, "glob", "project", json!({
        "operation":"driveGlob", "path":"/mnt", "pattern":"**/statement.pdf", "projectFirst":true,
    })).await.unwrap();
    assert_eq!(project_hit["paths"], json!(["/project/statement.pdf"]));
    let disk_hit = sandbox
        .call(
            &scope,
            "glob",
            "disk",
            json!({
                "operation":"driveGlob", "path":mounted.rsplit_once('/').unwrap().0,
                "pattern":"statement.pdf", "projectFirst":false,
            }),
        )
        .await
        .unwrap();
    assert_eq!(disk_hit["paths"], json!([mounted]));
    let downloaded = sandbox
        .call(
            &scope,
            "read_file",
            "pdf",
            json!({
                "operation":"download", "path":mounted
            }),
        )
        .await
        .unwrap();
    assert_eq!(
        downloaded["data"],
        STANDARD.encode(std::fs::read(&pdf).unwrap())
    );
    let denied = sandbox
        .call(
            &scope,
            "write_file",
            "drive-write",
            json!({
                "operation":"upload", "path":mounted, "data":STANDARD.encode(b"overwrite")
            }),
        )
        .await;
    assert!(denied.is_err());
    assert_eq!(std::fs::read(pdf).unwrap(), b"%PDF-1.4\nfixture\n%%EOF");
}

#[cfg(windows)]
#[path = "agent_swe_project_tests.rs"]
mod real_project;

#[cfg(windows)]
#[tokio::test]
#[ignore = "isolated SQLite operation journal and NTFS"]
async fn t11_f1_f2_duplicate_callbacks_and_partial_receipts() {
    let (dir, _project, store) = writeback_fixture().await;
    let archive = dir.path().join("archived");
    let event = json!({"object":"O-308"});
    let (first, second) = tokio::join!(
        store.begin_operation("E7", "archive", &event),
        store.begin_operation("E7", "archive", &event),
    );
    let mut applied = 0;
    for result in [first, second] {
        match result {
            Ok(None) => {
                std::fs::File::create_new(&archive)
                    .unwrap()
                    .write_all(b"succeeded")
                    .unwrap();
                applied += 1;
                store
                    .finish_operation("E7", "succeeded", false)
                    .await
                    .unwrap();
            }
            Err(e) => assert_eq!(e.code, "ai.agent_operation_uncertain"),
            _ => panic!("unexpected reservation"),
        }
    }
    assert_eq!(applied, 1);
    assert_eq!(store.operation_count("archive").await.unwrap(), 1);
    assert_eq!(std::fs::read(&archive).unwrap(), b"succeeded");
    let reopened = sqlx::SqlitePool::connect_with(
        sqlx::sqlite::SqliteConnectOptions::new().filename(dir.path().join("agent.sqlite")),
    )
    .await
    .unwrap();
    let recovered = AgentJournal::new(&reopened, &store.thread, &store.task);
    let mut writes = [0; 3];
    for pass in 0..2 {
        for (i, (id, value)) in [("A", 10), ("B", 20), ("C", 30)].into_iter().enumerate() {
            let path = dir.path().join(id);
            if pass == 0 {
                std::fs::write(&path, "0").unwrap();
            }
            let args = json!({"id":id,"value":value});
            let failed = id == "B";
            let reader = if pass == 0 { &store } else { &recovered };
            let result = reader.begin_operation(id, "update", &args).await.unwrap();
            if pass == 0 {
                assert!(result.is_none());
                if !failed {
                    std::fs::write(&path, value.to_string()).unwrap();
                    writes[i] += 1;
                }
                store
                    .finish_operation(id, if failed { "invalid field" } else { id }, failed)
                    .await
                    .unwrap();
            } else {
                assert_eq!(
                    result,
                    Some((if failed { "invalid field" } else { id }.into(), failed))
                );
                assert_eq!(
                    std::fs::read_to_string(&path).unwrap(),
                    if failed { 0 } else { value }.to_string()
                );
            }
        }
    }
    assert_eq!(writes, [1, 0, 1]);
    reopened.close().await;
}

#[cfg(windows)]
#[tokio::test]
#[ignore = "isolated SQLite journal and independent durable service fixture"]
async fn t11_f3_lookup_by_business_key_after_commit_without_a_receipt() {
    let (dir, _project, host) = writeback_fixture().await;
    let (thread, task) = (host.thread.clone(), host.task.clone());
    let key = "PR-17";
    let args = json!({"key":key,"quantity":4});
    let remote = dir.path().join("order-service");
    std::fs::create_dir(&remote).unwrap();
    let order = json!({"id":"O-308","quantity":4,"receipt":"receipt-77"});
    let mut create_requests = 0;
    let mut lookups = 0;
    // The fixture exposes create and lookup by key. The host journal decides which is legal.
    let mut dispatch = |reservation: AppResult<Option<(String, bool)>>| match reservation {
        Ok(None) => {
            create_requests += 1;
            std::fs::File::create_new(remote.join(key))
                .unwrap()
                .write_all(order.to_string().as_bytes())
                .unwrap();
            order.clone()
        }
        Err(error) if error.code == "ai.agent_operation_uncertain" => {
            lookups += 1;
            serde_json::from_slice(&std::fs::read(remote.join(key)).unwrap()).unwrap()
        }
        other => panic!("unexpected reservation {other:?}"),
    };
    dispatch(host.begin_operation(key, "create-order", &args).await);
    drop(host); // Remote commit has returned, the local acknowledgement has not happened.
    let pool = sqlx::SqlitePool::connect_with(
        sqlx::sqlite::SqliteConnectOptions::new().filename(dir.path().join("agent.sqlite")),
    )
    .await
    .unwrap();
    let recovered = AgentJournal::new(&pool, &thread, &task);
    let receipt = dispatch(recovered.begin_operation(key, "create-order", &args).await);
    assert_eq!(receipt, order);
    recovered
        .finish_operation(key, &receipt.to_string(), false)
        .await
        .unwrap();
    assert_eq!(
        recovered
            .begin_operation(key, "create-order", &args)
            .await
            .unwrap(),
        Some((order.to_string(), false))
    );
    assert_eq!((create_requests, lookups), (1, 1));
    assert_eq!(std::fs::read_dir(remote).unwrap().count(), 1);
    pool.close().await;
}

#[cfg(windows)]
#[tokio::test]
#[ignore = "WSL task environment and NTFS transaction"]
async fn t11_f5_truncated_zip_does_not_replace_verified_archive() {
    use crate::modules::ai::sandbox::{Sandbox, Scope};
    let (dir, project, store) = writeback_fixture().await;
    let path = dir.path().join("project").join("export.zip");
    let old = zip::ZipWriter::new(std::io::Cursor::new(Vec::new()))
        .finish()
        .unwrap()
        .into_inner();
    std::fs::write(&path, &old).unwrap();
    let cancellation = CancellationToken::new();
    let scope = Scope {
        project: Some(&project),
        store: &store,
        slots: Arc::new(Semaphore::new(4)),
        cancellation: &cancellation,
    };
    let mut sandbox = Sandbox::default();
    let err = sandbox
        .call(
            &scope,
            "execute",
            "bad-export",
            json!({"operation":"run","command":"printf PK > export.zip"}),
        )
        .await
        .unwrap_err();
    assert_eq!(err.code, "ai.agent_artifact_invalid");
    assert_eq!(std::fs::read(&path).unwrap(), old);
    sandbox.close().await.unwrap();
}

#[cfg(windows)]
#[tokio::test]
#[ignore = "requires WSL test parent and task shell"]
async fn partial_wsl_batch_recovers_only_conflicting_file() {
    use crate::modules::ai::sandbox::{Sandbox, Scope};
    let (_dir, _project, store) = writeback_fixture().await;
    let dir = tempfile::tempdir_in(std::env::var_os("TOOLBOX_TEST_WSL_PARENT").unwrap()).unwrap();
    let root = dir.path();
    std::fs::write(root.join(".toolbox-project"), "test").unwrap();
    std::fs::create_dir_all(root.join("agent-runtime/test")).unwrap();
    for n in 0..110 {
        std::fs::write(root.join(format!("f{n}")), "old").unwrap();
    }
    let project = Arc::new(ProjectRun::open(root, "test").unwrap());
    let snapshot = project.sandbox_snapshot().unwrap();
    assert!(snapshot.partial && !snapshot.layout.contains_key("/project/agent-runtime/test"));
    let token = CancellationToken::new();
    let scope = Scope {
        project: Some(&project),
        store: &store,
        slots: Arc::new(Semaphore::new(4)),
        cancellation: &token,
    };
    let mut sandbox = Sandbox::default();
    sandbox
        .call(
            &scope,
            "project_edit",
            "begin",
            json!({"operation":"beginEdit"}),
        )
        .await
        .unwrap();
    let new = "agent-runtime/test/new.mjs";
    for name in ["f1", new] {
        let path = format!("/project/{name}");
        sandbox.materialize(&scope, &path).await.unwrap();
        sandbox
            .call(
                &scope,
                "write_file",
                name,
                json!({"operation":"upload","path":path,"data":STANDARD.encode("candidate")}),
            )
            .await
            .unwrap();
    }
    let verify = json!({"operation":"verifyEdit","command":"test -f agent-runtime/test/new.mjs"});
    std::fs::write(root.join("f1"), "external").unwrap();
    let err = sandbox
        .call(&scope, "project_edit", "first", verify.clone())
        .await
        .unwrap_err();
    assert_eq!(err.code, "ai.task_writeback_conflict");
    assert!(!root.join(new).exists());
    assert_eq!(std::fs::read(root.join("f1")).unwrap(), b"external");
    assert!(err.message.contains("/project/f1"), "{}", err.message);
    let refresh = json!({"operation":"refreshEdit","path":"/project/f1"});
    let first = sandbox
        .call(&scope, "project_edit", "refresh1", refresh.clone())
        .await
        .unwrap();
    let mut sandbox = Sandbox::default();
    let blocked = sandbox
        .call(&scope, "project_edit", "pending", verify.clone())
        .await
        .unwrap_err();
    assert_eq!(blocked.code, "ai.task_writeback_conflict");
    let resolve =
        |v: &serde_json::Value| json!({"operation":"refreshEdit","path":"/project/f1","version":v});
    std::fs::write(root.join("f1"), "external2").unwrap();
    assert_eq!(
        sandbox
            .call(&scope, "project_edit", "stale", resolve(&first["version"]))
            .await
            .unwrap_err()
            .code,
        "ai.task_writeback_conflict"
    );
    let second = sandbox
        .call(&scope, "project_edit", "refresh2", refresh)
        .await
        .unwrap();
    let read = sandbox
        .call(
            &scope,
            "read_file",
            "current",
            json!({"operation":"download","path":second["current"]}),
        )
        .await
        .unwrap();
    assert_eq!(read["data"], STANDARD.encode("external2"));
    sandbox.call(&scope,"edit_file","merge",json!({"operation":"upload","path":"/project/f1","data":STANDARD.encode("external2+candidate")})).await.unwrap();
    sandbox
        .call(
            &scope,
            "project_edit",
            "resolve",
            resolve(&second["version"]),
        )
        .await
        .unwrap();
    let mut recovered = Sandbox::default();
    let result = recovered
        .call(&scope, "project_edit", "publish", verify)
        .await
        .unwrap();
    assert_eq!(result["receipt"]["status"], "written_and_verified");
    assert_eq!(result["receipt"]["operations"].as_array().unwrap().len(), 2);
    assert_eq!(
        std::fs::read(root.join("f1")).unwrap(),
        b"external2+candidate"
    );
    assert_eq!(std::fs::read(root.join(new)).unwrap(), b"candidate");
    let other = "agent-runtime/test/concurrent.mjs";
    std::fs::write(root.join(other), "other").unwrap();
    let err=recovered.call(&scope,"write_file","competing",json!({"operation":"upload","path":format!("/project/{other}"),"data":STANDARD.encode("mine")})).await.unwrap_err();
    assert_eq!(err.code, "ai.task_writeback_conflict");
    assert!(err.message.contains(other));
    assert_eq!(std::fs::read(root.join(other)).unwrap(), b"other");
    recovered.call(&scope,"write_file","direct",json!({"operation":"upload","path":"/project/agent-runtime/test/direct.mjs","data":STANDARD.encode("direct")})).await.unwrap();
    assert_eq!(
        std::fs::read(root.join("agent-runtime/test/direct.mjs")).unwrap(),
        b"direct"
    );
    recovered.close().await.unwrap();
}

#[cfg(windows)]
#[tokio::test]
#[ignore = "requires WSL test parent and task shell"]
async fn partial_wsl_batch_seven_files_and_parent_races() {
    use crate::modules::ai::sandbox::{Sandbox, Scope};
    let (_dir, _project, store) = writeback_fixture().await;
    let dir = tempfile::tempdir_in(std::env::var_os("TOOLBOX_TEST_WSL_PARENT").unwrap()).unwrap();
    let root = dir.path();
    std::fs::write(root.join(".toolbox-project"), "test").unwrap();
    std::fs::create_dir_all(root.join("agent-runtime/test")).unwrap();
    std::fs::create_dir_all(root.join("src-tauri/src/modules/ai")).unwrap();
    for n in 0..110 {
        std::fs::write(root.join(format!("f{n}")), "old").unwrap();
    }
    let project = Arc::new(ProjectRun::open(root, "test").unwrap());
    let token = CancellationToken::new();
    let scope = Scope {
        project: Some(&project),
        store: &store,
        slots: Arc::new(Semaphore::new(4)),
        cancellation: &token,
    };
    let mut sandbox = Sandbox::default();
    let begin = json!({"operation":"beginEdit"});
    sandbox
        .call(&scope, "project_edit", "begin", begin.clone())
        .await
        .unwrap();
    let files = [
        "f1",
        "f2",
        "f3",
        "f4",
        "f5",
        "agent-runtime/test/new.mjs",
        "src-tauri/src/modules/ai/new.rs",
    ];
    let upload = |name: &str| json!({"operation":"upload","path":format!("/project/{name}"),"data":STANDARD.encode("candidate")});
    for name in files {
        sandbox
            .materialize(&scope, &format!("/project/{name}"))
            .await
            .unwrap();
        sandbox
            .call(&scope, "write_file", name, upload(name))
            .await
            .unwrap();
    }
    let verify = json!({"operation":"verifyEdit","command":"test -f agent-runtime/test/new.mjs && test -f src-tauri/src/modules/ai/new.rs"});
    let result = sandbox
        .call(&scope, "project_edit", "publish", verify.clone())
        .await
        .unwrap();
    assert_eq!(result["receipt"]["operations"].as_array().unwrap().len(), 7);
    for name in files {
        assert_eq!(std::fs::read(root.join(name)).unwrap(), b"candidate");
    }
    sandbox
        .call(&scope, "project_edit", "again", begin)
        .await
        .unwrap();
    sandbox
        .call(&scope, "write_file", "missing", upload("future/x"))
        .await
        .unwrap();
    std::fs::create_dir(root.join("future")).unwrap();
    let err = sandbox
        .call(&scope, "project_edit", "race", verify)
        .await
        .unwrap_err();
    assert_eq!(err.code, "ai.task_writeback_conflict");
    assert!(err.message.contains("future"));
    assert!(!root.join("future/x").exists());
    sandbox.close().await.unwrap();
}

#[cfg(windows)]
#[tokio::test]
async fn partial_ntfs_legacy_snapshot_probes_and_rechecks_unknown_parent() {
    use crate::modules::ai::sandbox::{Sandbox, Scope};
    let (_dir, project, store) = writeback_fixture().await;
    let root = project.directory();
    std::fs::create_dir_all(root.join("agent-runtime/test")).unwrap();
    let token = CancellationToken::new();
    let scope = Scope {
        project: Some(&project),
        store: &store,
        slots: Arc::new(Semaphore::new(4)),
        cancellation: &token,
    };
    assert!(store.sandbox_origin().await.unwrap().is_none());
    let origin = json!({"files":{},"partial":true,"listing_truncated":true});
    store
        .finish_operation("sandbox-origin", &origin.to_string(), false)
        .await
        .unwrap();
    let upload = |name: &str| json!({"operation":"upload","path":format!("/project/agent-runtime/test/{name}"),"data":STANDARD.encode("candidate")});
    let mut sandbox = Sandbox::default();
    let receipt = sandbox
        .call(&scope, "write_file", "create", upload("first"))
        .await
        .unwrap();
    assert_eq!(
        receipt["receipt"]["operations"].as_array().unwrap().len(),
        1
    );
    assert_eq!(
        std::fs::read(root.join("agent-runtime/test/first")).unwrap(),
        b"candidate"
    );
    std::fs::rename(
        root.join("agent-runtime/test"),
        root.join("agent-runtime/original"),
    )
    .unwrap();
    std::fs::create_dir(root.join("agent-runtime/test")).unwrap();
    let mut restored = Sandbox::default();
    let err = restored
        .call(&scope, "write_file", "replace", upload("second"))
        .await
        .unwrap_err();
    assert_eq!(err.code, "ai.task_writeback_conflict");
    assert!(
        err.message.contains("agent-runtime/test"),
        "{}",
        err.message
    );
    assert!(!root.join("agent-runtime/test/second").exists());
}

#[cfg(windows)]
#[tokio::test]
#[ignore = "requires Windows writeback, a real WSL worker and NTFS"]
async fn team_staged_edit_survives_disconnect_and_publishes_only_the_checked_batch() {
    use crate::modules::ai::sandbox::{Sandbox, Scope};
    let (dir, project, store) = writeback_fixture().await;
    let root = dir.path().join("project");
    let original = root.join("data.py");
    let token = CancellationToken::new();
    let scope = Scope {
        project: Some(&project),
        store: &store,
        slots: Arc::new(Semaphore::new(4)),
        cancellation: &token,
    };
    let upload = |path: &str, bytes: &str| {
        json!({
            "operation":"upload","path":format!("/project/{path}"),"data":STANDARD.encode(bytes)
        })
    };
    let mut first = Sandbox::default();
    first.stage_team_project();
    let out = first
        .call(
            &scope,
            "edit_file",
            "definition",
            upload("data.py", "def renamed(): return 23\n"),
        )
        .await
        .unwrap();
    assert_eq!(out["receipt"]["status"], "staging");
    assert_eq!(std::fs::read(&original).unwrap(), b"old");
    first.close().await.unwrap();
    drop(first);
    let mut next = Sandbox::default();
    next.stage_team_project();
    next.restore_saved(&store, scope.slots.clone())
        .await
        .unwrap();
    assert!(next.is_staging());
    let verify = json!({"operation":"verifyEdit","command":"test -f use.py && python3 use.py"});
    let failed = next
        .call(&scope, "project_edit", "incomplete", verify.clone())
        .await
        .unwrap();
    assert_eq!(failed["exitCode"], 1, "{failed}");
    assert_eq!(std::fs::read(&original).unwrap(), b"old");
    next.call(
        &scope,
        "write_file",
        "caller",
        upload(
            "use.py",
            "from data import renamed\nassert renamed() == 23\n",
        ),
    )
    .await
    .unwrap();
    assert!(!root.join("use.py").exists());
    let published = next
        .call(&scope, "project_edit", "complete", verify.clone())
        .await
        .unwrap();
    assert_eq!(
        published["receipt"]["status"], "written_and_verified",
        "{published}"
    );
    assert_eq!(
        published["receipt"]["readback"].as_object().unwrap().len(),
        2
    );
    assert_eq!(
        std::fs::read(&original).unwrap(),
        b"def renamed(): return 23\n"
    );
    assert!(root.join("use.py").is_file());
    assert!(!next.is_staging());
    std::fs::write(&original, "user-edit").unwrap();
    next.call(&scope, "project_edit", "complete", verify)
        .await
        .unwrap();
    assert_eq!(std::fs::read(&original).unwrap(), b"user-edit");
    let cmd = json!({"operation":"run","command":"echo staged > later.txt"});
    let later = next.call(&scope, "execute", "shell", cmd).await.unwrap();
    assert_eq!(later["receipt"]["status"], "staging", "{later}");
    assert!(!root.join("later.txt").exists());
    next.close().await.unwrap();
}
