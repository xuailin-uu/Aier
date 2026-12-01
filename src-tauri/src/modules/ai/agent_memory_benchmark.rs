use super::*;
use crate::modules::ai::{agent_memory, agent_repair, projects};
use serde::Deserialize;
use tokio_util::sync::CancellationToken;

#[derive(Deserialize)]
struct Fixture {
    version: u32,
    lifecycle: Vec<LifecycleCase>,
    corpus: Vec<RepairInput>,
    #[serde(rename = "otherProject")]
    other_project: RepairInput,
    retrieval: Vec<RetrievalCase>,
}

#[derive(Deserialize)]
struct LifecycleCase {
    id: String,
    scope: String,
    query: String,
    steps: Vec<Step>,
}

#[derive(Deserialize)]
struct Step {
    scope: Option<String>,
    #[serde(flatten)]
    operation: Operation,
}

#[derive(Deserialize)]
#[serde(tag = "op", rename_all = "lowercase")]
enum Operation {
    Remember { command: String },
    Correct { command: String },
    Forget { command: String },
    Repair { repair: RepairInput },
    History,
}

#[derive(Deserialize)]
struct RepairInput {
    old: String,
    current: String,
    source: String,
}

impl RepairInput {
    fn confirmed_repair(&self) -> agent_repair::Repair {
        let document =
            |path: &str| agent_repair::Method::from_command(&format!("cat '{path}'")).unwrap();
        // The end-to-end T011 test covers proof validation. This corpus starts after that boundary.
        agent_repair::Repair {
            old: document(&self.old),
            current: document(&self.current),
            source: document(&self.source),
            task: uuid::Uuid::nil(),
            verified_call_sha256: "0".repeat(64),
        }
    }
}

#[derive(Deserialize)]
struct RetrievalCase {
    id: String,
    collection: String,
    query: String,
}

struct Workspace(tempfile::TempDir);

impl Workspace {
    fn new() -> Self {
        Self(
            tempfile::Builder::new()
                .prefix("agent-memory-host-v2-")
                .tempdir()
                .unwrap(),
        )
    }

    fn create_scope(&self, scope: &str) {
        let parent = self.0.path().join(scope);
        std::fs::create_dir(&parent).unwrap();
        let project = projects::NewProject::create(&parent, "duplicate".into(), scope).unwrap();
        if scope == "read-only" {
            std::fs::write(
                project.path().join("config.toml"),
                "version=1\n[policy]\nallow_file_creation=false\n",
            )
            .unwrap();
        }
    }

    fn memory(&self, scope: &str, question: &str) -> agent_memory::Memory {
        let project = (scope != "personal").then(|| {
            let directory = self.0.path().join(scope).join("duplicate");
            Arc::new(projects::ProjectRun::open(&directory, scope).unwrap())
        });
        agent_memory::Memory::new(self.0.path().join("memory"), project, question)
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "Windows host, driven by the isolated 30-case memory comparison"]
async fn memory_benchmark_v2() {
    let fixture: Fixture = serde_json::from_str(include_str!(
        "../../../../test/fixtures/agent-memory/cases-v2.json"
    ))
    .unwrap();
    assert_eq!(fixture.version, 2);
    assert_eq!(fixture.lifecycle.len(), 12);
    assert_eq!(fixture.retrieval.len(), 18);

    let slots = Arc::new(Semaphore::new(4));
    let cancel = CancellationToken::new();
    let mut lifecycle = Vec::new();
    for case in fixture.lifecycle {
        let workspace = Workspace::new();
        let scopes = case
            .steps
            .iter()
            .map(|step| step.scope.as_deref().unwrap_or(&case.scope))
            .chain([case.scope.as_str()])
            .filter(|scope| *scope != "personal")
            .collect::<std::collections::BTreeSet<_>>();
        for scope in scopes {
            workspace.create_scope(scope);
        }
        let mut operations = Vec::new();
        for step in case.steps {
            let scope = step.scope.as_deref().unwrap_or(&case.scope);
            let memory = workspace.memory(scope, "");
            let result = match step.operation {
                Operation::Remember { command }
                | Operation::Correct { command }
                | Operation::Forget { command } => {
                    let action = agent_memory::explicit_action(&command)
                        .unwrap_or_else(|| panic!("{} cannot parse {command}", case.id));
                    memory.apply(&action, slots.clone(), &cancel).await
                }
                Operation::Repair { repair } => {
                    memory.save_repair(repair.confirmed_repair(), &cancel)
                }
                Operation::History => {
                    // The v1 conversation test exercises the actual replay entry point.
                    operations.push(json!({"status": "ignored"}));
                    continue;
                }
            };
            operations.push(match result {
                Ok(receipt) => json!({"status": "applied", "receipt": receipt}),
                Err(error) => json!({"status": "rejected", "code": error.code}),
            });
        }
        // All write handles above have been dropped. Read the committed data through a new instance.
        let snapshot = workspace.memory(&case.scope, &case.query).snapshot();
        lifecycle.push(json!({"id": case.id, "operations": operations, "snapshot": snapshot}));
    }

    let workspace = Workspace::new();
    for scope in ["standard", "crowded", "other-project"] {
        workspace.create_scope(scope);
        let memory = workspace.memory(scope, "");
        if scope == "other-project" {
            memory
                .save_repair(fixture.other_project.confirmed_repair(), &cancel)
                .unwrap();
        } else {
            let count = if scope == "standard" { 12 } else { 24 };
            for repair in fixture.corpus.iter().take(count) {
                memory
                    .save_repair(repair.confirmed_repair(), &cancel)
                    .unwrap();
            }
        }
    }
    let retrieval = fixture
        .retrieval
        .into_iter()
        .map(|case| {
            let snapshot = workspace.memory(&case.collection, &case.query).snapshot();
            json!({"id": case.id, "snapshot": snapshot})
        })
        .collect::<Vec<_>>();
    println!(
        "MEMORY_V2_HOST {}",
        json!({"lifecycle": lifecycle, "retrieval": retrieval})
    );
}
