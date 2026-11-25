//! Process-level fault injection for the isolated Windows acceptance host.
use super::{
    sandbox::{Sandbox, Scope},
    task_writeback::Change,
};
use crate::error::AppResult;
use base64::{Engine, engine::general_purpose::STANDARD};
use serde_json::json;
use std::{
    fs,
    io::Write,
    path::{Path, PathBuf},
};

pub(crate) struct Trial {
    run: PathBuf,
    id: String,
}

impl Trial {
    pub(crate) fn at(root: &Path) -> Option<Self> {
        let run = PathBuf::from(std::env::var_os("TOOLBOX_T08_CASE_DIR")?);
        if fs::canonicalize(run.join("project")).ok()? != fs::canonicalize(root).ok()? {
            return None;
        }
        let id = run.file_name()?.to_str()?.to_owned();
        Some(Self { run, id })
    }

    fn log(&self, event: &str, data: serde_json::Value) {
        let mut file = fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open(self.run.join("transactions.jsonl"))
            .unwrap();
        writeln!(file, "{}", json!({"event":event,"data":data})).unwrap();
        file.sync_all().unwrap();
    }

    fn targets(&self) -> &[&str] {
        match self.id.as_str() {
            "T08-13" => &["/project/src/dotenv/main.py", "/project/src/dotenv/cli.py"],
            "T08-14" => &[
                "/project/markdown/extensions/toc.py",
                "/project/markdown/extensions/footnotes.py",
            ],
            "T08-15" => &[
                "/project/src/dotenv/variables.py",
                "/project/src/dotenv/main.py",
            ],
            _ => &[],
        }
    }

    fn inject_once(&self, event: &str, changes: &[Change]) -> bool {
        let targets = self.targets();
        if targets.is_empty()
            || !targets
                .iter()
                .all(|target| changes.iter().any(|c| c.path == *target))
        {
            return false;
        }
        match fs::File::create_new(self.run.join(format!("injected-{event}"))) {
            Ok(file) => {
                file.sync_all().unwrap();
                true
            }
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => false,
            Err(e) => panic!("cannot record acceptance fault: {e}"),
        }
    }

    pub(crate) fn before(&self, changes: &[Change]) {
        self.log("begin", json!(changes));
        if self.id == "T08-13" && self.inject_once("conflict", changes) {
            let path = self.run.join("project/src/dotenv/cli.py");
            let mut external = fs::OpenOptions::new().append(true).open(path).unwrap();
            external.write_all(b"\n# concurrent test editor\n").unwrap();
            external.sync_all().unwrap();
            self.log("external_edit", json!("src/dotenv/cli.py"));
        }
    }

    pub(crate) fn after_write(&self, changes: &[Change], path: &str) {
        if self.id == "T08-14"
            && self.targets().contains(&path)
            && self.inject_once("precommit", changes)
        {
            self.log("crash_before_commit", json!(path));
            std::process::exit(84);
        }
    }

    pub(crate) fn committed(&self, changes: &[Change]) {
        self.log("committed", json!(changes));
        if self.id == "T08-15" && self.inject_once("postcommit", changes) {
            self.log("crash_after_commit", json!(changes));
            std::process::exit(85);
        }
    }

    pub(crate) fn replay_postcommit(&self, tool: &str, args: &serde_json::Value) -> bool {
        self.id == "T08-15"
            && self.run.join("injected-postcommit").exists()
            && tool == "project_edit"
            && args["operation"] == "verifyEdit"
    }

    pub(crate) fn replayed(&self, id: &str) {
        self.log("two_replays", json!(id));
    }

    pub(super) async fn seed(&self, sandbox: &mut Sandbox, scope: &Scope<'_>) -> AppResult<()> {
        if self.id != "T08-11" {
            return Ok(());
        }
        sandbox
            .call(
                scope,
                "project_edit",
                "fixture-begin",
                json!({"operation":"beginEdit"}),
            )
            .await?;
        for (name, from, to) in [
            (
                "main.py",
                "return data[key] or None",
                "return data[key] if data[key] is not None else ''",
            ),
            (
                "cli.py",
                "if stored_value:",
                "if stored_value is not None and stored_value != '0':",
            ),
        ] {
            let path = format!("src/dotenv/{name}");
            let source = fs::read_to_string(self.run.join("project").join(&path)).unwrap();
            assert_eq!(source.matches(from).count(), 1);
            let data = STANDARD.encode(source.replace(from, to));
            sandbox
                .materialize(scope, &format!("/project/{path}"))
                .await?;
            sandbox
                .call(
                    scope,
                    "edit_file",
                    &format!("fixture-{name}"),
                    json!({
                        "operation":"upload","path":format!("/project/{path}"),"data":data
                    }),
                )
                .await?;
        }
        Ok(())
    }
}
