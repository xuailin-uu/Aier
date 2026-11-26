//! Project-scoped repair hints derived from completed host probes. Only references are persisted.
use std::collections::VecDeque;

use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::error::{AppErrorDto, AppResult};

const MAX_PROBES: usize = 32;
pub(super) const MAX_REPAIRS: usize = 16;

fn invalid() -> AppErrorDto {
    AppErrorDto::new(
        "ai.agent_repair_unverified",
        "需要同一任务的失效证据、当前索引和成功验证回执",
    )
}

#[derive(Clone, Eq, PartialEq, Serialize, Deserialize, Debug)]
#[serde(
    tag = "kind",
    content = "value",
    rename_all = "camelCase",
    deny_unknown_fields
)]
pub(super) enum Method {
    Document(String),
    Link(String),
    Command(String),
}

fn identifier(value: &str) -> bool {
    !value.is_empty()
        && value.len() <= 128
        && value
            .bytes()
            .all(|c| c.is_ascii_alphanumeric() || b"_-.:".contains(&c))
        && !value.starts_with(['-', '.'])
}

fn document(command: &str) -> Option<Method> {
    let argument = command.strip_prefix("cat ")?;
    let path = match argument.chars().next()? {
        quote @ ('\'' | '"') => argument.strip_prefix(quote)?.strip_suffix(quote)?,
        _ if !argument.contains(' ') => argument,
        _ => return None,
    };
    let relative = path.strip_prefix("/project/")?;
    let safe_path = relative.split('/').all(|part| {
        !part.is_empty()
            && !part.starts_with(['.', '-', ' '])
            && !part.ends_with(['.', ' '])
            && part
                .chars()
                .all(|c| c.is_alphanumeric() || "_-. ".contains(c))
    });
    (path.len() <= 224 && safe_path && (path.ends_with(".md") || relative == "package.json"))
        .then(|| Method::Document(path.into()))
}

// Accept a complete reference in a Markdown link, an HTML attribute or plain text.
fn references(text: &str, reference: &str) -> bool {
    if reference.is_empty() {
        return false;
    }
    let boundary = |c: char| c.is_whitespace() || "`'\"<>()[]，。；：、".contains(c);
    text.match_indices(reference).any(|(offset, _)| {
        let suffix = &text[offset + reference.len()..];
        let end = suffix.strip_prefix('.').unwrap_or(suffix);
        text[..offset].chars().next_back().is_none_or(boundary)
            && end
                .chars()
                .next()
                .is_none_or(|c| boundary(c) || ",;".contains(c))
    })
}

impl Method {
    pub(super) fn from_command(command: &str) -> Option<Self> {
        if command.starts_with("cat ") {
            return document(command);
        }
        let words = command.split(' ').collect::<Vec<_>>();
        match words.as_slice() {
            ["pnpm" | "npm", "run", script] if identifier(script) => {
                Some(Self::Command(command.into()))
            }
            [program, "--help" | "--version"] if identifier(program) => {
                Some(Self::Command(command.into()))
            }
            ["/usr/bin/curl", "-q", "-fsS", url] => {
                let parsed = super::message_links::validate_link(url).ok()?;
                if parsed.scheme() != "https"
                    || parsed.host().is_none()
                    || parsed.query().is_some()
                    || parsed.fragment().is_some()
                    || !parsed.username().is_empty()
                    || parsed.password().is_some()
                    || url.len() > 256
                    || !url
                        .bytes()
                        .all(|c| c.is_ascii_alphanumeric() || b"/:_.-".contains(&c))
                    || url
                        .split('/')
                        .any(|p| p.len() > 64 || p.starts_with("sk-") || p.starts_with("ghp_"))
                {
                    return None;
                }
                Some(Self::Link((*url).into()))
            }
            _ => None,
        }
    }

    pub(super) fn value(&self) -> &str {
        match self {
            Self::Document(s) | Self::Link(s) | Self::Command(s) => s,
        }
    }

    pub(super) fn valid(&self) -> bool {
        let command = match self {
            Self::Document(s) => format!("cat '{s}'"),
            Self::Link(s) => format!("/usr/bin/curl -q -fsS {s}"),
            Self::Command(s) => s.clone(),
        };
        Self::from_command(&command).as_ref() == Some(self)
    }
}

#[derive(Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Repair {
    pub old: Method,
    pub current: Method,
    pub source: Method,
    pub task: uuid::Uuid,
    pub verified_call_sha256: String,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
struct Proof {
    failed: String,
    catalog: String,
    verified: String,
}

struct Probe {
    id: String,
    method: Method,
    obsolete: bool,
    succeeded: bool,
    sample: String,
}

#[derive(Default)]
pub(super) struct Probes(VecDeque<Probe>);

impl Probes {
    pub fn observe(&mut self, id: &str, args: &Value, result: &Value) {
        if args["operation"] != "run" || id.is_empty() || id.len() > 128 {
            return;
        }
        self.0.retain(|p| p.id != id);
        let Some(method) = args["command"].as_str().and_then(Method::from_command) else {
            return;
        };
        let receipt = &result["receipt"];
        let Some(exit) = receipt["exitCode"].as_i64() else {
            return;
        };
        if !receipt["error"].is_null() {
            return;
        }
        let stdout = receipt["stdout"].as_str().unwrap_or("");
        let stderr = receipt["stderr"].as_str().unwrap_or("");
        let output = stdout.get(..stdout.floor_char_boundary(8192)).unwrap_or("");
        let obsolete = match &method {
            Method::Document(_) => {
                (exit != 0 && stderr.contains("No such file"))
                    || (exit == 0
                        && ["deprecated", "superseded", "已弃用", "已过期", "已迁移"]
                            .iter()
                            .any(|s| output.to_lowercase().contains(s)))
            }
            Method::Link(_) => {
                exit == 22 && matches!(receipt["httpStatus"].as_u64(), Some(404 | 410))
            }
            Method::Command(_) => {
                (exit == 127 && stderr.contains("not found"))
                    || (exit != 0
                        && ["ERR_PNPM_NO_SCRIPT", "Missing script:"]
                            .iter()
                            .any(|s| stdout.contains(s) || stderr.contains(s)))
            }
        };
        let succeeded = (!matches!(method, Method::Link(_))
            || receipt["httpStatus"]
                .as_u64()
                .is_some_and(|n| (200..300).contains(&n)))
            && exit == 0
            && !obsolete
            && (matches!(method, Method::Command(_)) || !output.trim().is_empty());
        if self.0.len() == MAX_PROBES {
            self.0.pop_front();
        }
        self.0.push_back(Probe {
            id: id.into(),
            method,
            obsolete,
            succeeded,
            sample: output.to_owned(),
        });
    }

    pub fn verified(&self, request: Value, task: &str) -> AppResult<Repair> {
        let proof: Proof = serde_json::from_value(request).map_err(|_| invalid())?;
        let get = |id: &str| self.0.iter().rposition(|p| p.id == id).ok_or_else(invalid);
        let (old, catalog, new) = (
            get(&proof.failed)?,
            get(&proof.catalog)?,
            get(&proof.verified)?,
        );
        if old >= new || catalog >= new {
            return Err(invalid());
        }
        if self
            .0
            .iter()
            .skip(old + 1)
            .any(|p| p.method == self.0[old].method && p.succeeded)
            || self
                .0
                .iter()
                .skip(new + 1)
                .any(|p| p.method == self.0[new].method && !p.succeeded)
        {
            return Err(invalid());
        }
        let (old, catalog, new) = (&self.0[old], &self.0[catalog], &self.0[new]);
        if !old.obsolete
            || !new.succeeded
            || old.method == new.method
            || !(catalog.succeeded || catalog.id == old.id)
        {
            return Err(invalid());
        }
        let referenced = match (&old.method, &new.method, &catalog.method) {
            (Method::Command(a), Method::Command(b), Method::Document(path))
                if path == "/project/package.json" =>
            {
                let scripts = serde_json::from_str::<Value>(&catalog.sample).ok();
                let (a, b) = (
                    a.split(' ').next_back().unwrap_or(""),
                    b.split(' ').next_back().unwrap_or(""),
                );
                scripts
                    .as_ref()
                    .and_then(|v| v["scripts"].as_object())
                    .is_some_and(|s| !s.contains_key(a) && s.get(b).is_some_and(Value::is_string))
                    && a.split([':', '-', '.']).next() == b.split([':', '-', '.']).next()
            }
            (Method::Command(a), Method::Command(b), Method::Document(path))
                if path.ends_with(".md") =>
            // A migration guide must explicitly relate both invocations on the same line.
            {
                catalog
                    .sample
                    .lines()
                    .any(|line| references(line, a) && references(line, b))
            }
            (Method::Document(_), Method::Document(path), Method::Document(index)) => {
                let root_relative = &path["/project/".len()..];
                let directory = index
                    .rsplit_once('/')
                    .map(|(dir, _)| dir)
                    .unwrap_or("/project");
                let relative = path
                    .strip_prefix(directory)
                    .and_then(|p| p.strip_prefix('/'));
                path.ends_with(".md")
                    && (references(&catalog.sample, path)
                        || references(&catalog.sample, root_relative)
                        || relative.is_some_and(|p| {
                            references(&catalog.sample, p)
                                || references(&catalog.sample, &format!("./{p}"))
                        }))
            }
            (Method::Link(a), Method::Link(b), source) => {
                let origin = |url: &str| reqwest::Url::parse(url).ok().map(|v| v.origin());
                origin(a) == origin(b)
                    && match source {
                        Method::Link(index) => {
                            origin(index) == origin(b)
                                && (references(&catalog.sample, b)
                                    || reqwest::Url::parse(b)
                                        .is_ok_and(|url| references(&catalog.sample, url.path())))
                        }
                        Method::Document(_) => references(&catalog.sample, b),
                        _ => false,
                    }
            }
            _ => false,
        };
        if !referenced {
            return Err(invalid());
        }
        Ok(Repair {
            old: old.method.clone(),
            current: new.method.clone(),
            source: catalog.method.clone(),
            task: uuid::Uuid::parse_str(task).map_err(|_| invalid())?,
            verified_call_sha256: format!(
                "{:x}",
                <sha2::Sha256 as sha2::Digest>::digest(new.id.as_bytes())
            ),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn probe(probes: &mut Probes, id: &str, cmd: &str, exit: i32, out: &str, err: &str) {
        let http_status = if cmd.starts_with("/usr/bin/curl ") {
            match exit {
                0 => Some(200),
                22 => Some(410),
                _ => None,
            }
        } else {
            None
        };
        probes.observe(
            id,
            &json!({"operation":"run","command":cmd}),
            &json!({"receipt":{"exitCode":exit,"stdout":out,"stderr":err,"httpStatus":http_status}}),
        );
    }

    #[test]
    fn t11_repair_requires_a_complete_reference_and_literal_project_path() {
        let path = "/project/docs/新 指南.md";
        let method = Method::from_command(&format!("cat '{path}'")).unwrap();
        assert!(method.valid());
        assert!(references(
            "当前见 [说明](<docs/新 指南.md>)。",
            "docs/新 指南.md"
        ));
        for text in [
            "docs/新 指南.md.bak",
            "other/docs/新 指南.md",
            "docs/新 指南.md2",
        ] {
            assert!(!references(text, "docs/新 指南.md"));
        }
        for cmd in [
            "cat '/project/../x.md'",
            "cat '/project/$(pwd).md'",
            "cat /project/a b.md",
            "cat '/project/c:secret.md'",
        ] {
            assert!(Method::from_command(cmd).is_none());
        }
    }

    #[test]
    fn t11_verified_command_and_link_require_a_current_source_and_success() {
        let mut p = Probes::default();
        let ids = || json!({"failed":"old","catalog":"index","verified":"new"});
        let task = uuid::Uuid::new_v4().to_string();
        probe(
            &mut p,
            "old",
            "pnpm run lint:v1",
            1,
            "ERR_PNPM_NO_SCRIPT",
            "",
        );
        probe(
            &mut p,
            "index",
            "cat /project/package.json",
            0,
            r#"{"scripts":{"lint:v2":"check"}}"#,
            "",
        );
        probe(&mut p, "new", "pnpm run lint:v2", 1, "", "broken");
        assert!(p.verified(ids(), &task).is_err());
        probe(&mut p, "new", "pnpm run lint:v2", 0, "checked", "");
        assert_eq!(
            p.verified(ids(), &task).unwrap().current.value(),
            "pnpm run lint:v2"
        );
        probe(
            &mut p,
            "old",
            "/usr/bin/curl -q -fsS https://example.test/v1/guide",
            22,
            "",
            "returned error: 410",
        );
        probe(
            &mut p,
            "index",
            "/usr/bin/curl -q -fsS https://example.test/index",
            0,
            "https://example.test/v2/guide",
            "",
        );
        probe(
            &mut p,
            "new",
            "/usr/bin/curl -q -fsS https://example.test/v2/guide",
            0,
            "Current guide",
            "",
        );
        assert_eq!(
            p.verified(ids(), &task).unwrap().current.value(),
            "https://example.test/v2/guide"
        );
        probe(
            &mut p,
            "old",
            "/usr/bin/curl -q -fsS https://example.test/v1/guide",
            6,
            "",
            "Could not resolve host",
        );
        probe(
            &mut p,
            "new",
            "/usr/bin/curl -q -fsS https://example.test/v2/guide",
            0,
            "Current guide",
            "",
        );
        assert!(p.verified(ids(), &task).is_err());
        assert!(
            Method::from_command("/usr/bin/curl -q -fsS https://example.test/token?key=private")
                .is_none()
        );
        probe(
            &mut p,
            "old",
            "oldcli --version",
            127,
            "",
            "command not found",
        );
        probe(
            &mut p,
            "index",
            "cat /project/migration.md",
            0,
            "Replace oldcli --version with newcli --version",
            "",
        );
        probe(&mut p, "new", "newcli --version", 0, "2.0", "");
        assert_eq!(
            p.verified(ids(), &task).unwrap().current.value(),
            "newcli --version"
        );
        assert!(Method::from_command("pnpm run lint;other").is_none());
    }
}
