//! Configuration and tool registry prepared before the first project turn.
use std::sync::Arc;

use super::projects::ProjectRun;
use crate::error::{AppErrorDto, AppResult};
use crate::modules::mcp_plugins::AgentMcpTool;
use serde::Deserialize;

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Config {
    version: u8,
    #[serde(default = "enabled")]
    restore_session: bool,
    #[serde(default)]
    instructions: String,
    #[serde(default)]
    policy: Policy,
    #[serde(default)]
    environment: Environment,
}

fn enabled() -> bool {
    true
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Policy {
    #[serde(default = "enabled")]
    allow_file_creation: bool,
}
impl Default for Policy {
    fn default() -> Self {
        Self {
            allow_file_creation: true,
        }
    }
}

#[derive(Default, Deserialize)]
#[serde(deny_unknown_fields)]
struct Environment {
    timezone: Option<String>,
}

pub(super) struct ProjectAssembly {
    config: Option<String>,
    rules: Option<String>,
    pub restore_session: bool,
    pub tools: Vec<AgentMcpTool>,
    pub prompt: String,
    pub timezone: Option<String>,
}

impl ProjectAssembly {
    pub fn selected(name: &str, git: bool, rules: Option<String>) -> AppResult<Arc<Self>> {
        let kind = if git { "code repository" } else { "directory" };
        let mut prompt = format!("Selected work scope: {kind} ({name}).");
        if let Some(text) = &rules {
            prompt.push_str("\nProject AGENTS.md:\n");
            prompt.push_str(text);
        }
        // The Node protocol bounds project context in UTF-16 units. Multibyte
        // project rules can fit that contract even when their UTF-8 file exceeds 8 KiB.
        if prompt.encode_utf16().count() > 17_000 {
            return Err(AppErrorDto::new(
                "ai.project_config_invalid",
                "项目规则超出 17000 字符的上下文上限",
            ));
        }
        Ok(Arc::new(Self {
            config: None,
            rules,
            restore_session: true,
            tools: Vec::new(),
            prompt,
            timezone: None,
        }))
    }

    pub fn prepare(
        name: &str,
        config: Option<String>,
        rules: Option<String>,
        prior: Option<&Arc<Self>>,
    ) -> AppResult<Arc<Self>> {
        if let Some(prior) = prior
            && prior.config == config
            && prior.rules == rules
        {
            return Ok(prior.clone());
        }
        let invalid = || {
            AppErrorDto::new(
                "ai.project_config_invalid",
                "项目 config.toml 无效，请检查版本、字段和取值",
            )
        };
        let parsed: Config =
            toml::from_str(config.as_deref().unwrap_or("version = 1")).map_err(|_| invalid())?;
        if parsed.version != 1
            || parsed.instructions.len() > 4096
            || parsed.environment.timezone.as_deref().is_some_and(|tz| {
                tz.is_empty()
                    || tz.len() > 64
                    || !tz
                        .bytes()
                        .all(|b| b.is_ascii_alphanumeric() || b"/_+-".contains(&b))
            })
        {
            return Err(invalid());
        }
        let mut prompt = format!(
            "Project: {name}\nHost: {} / {}. Files and scratch space are scoped to this project.",
            std::env::consts::OS,
            std::env::consts::ARCH
        );
        let tools = if parsed.policy.allow_file_creation {
            vec![ProjectRun::tool()]
        } else {
            prompt.push_str("\nProject policy disables creating files.");
            vec![]
        };
        if !parsed.instructions.is_empty() {
            prompt.push_str("\nProject instructions:\n");
            prompt.push_str(&parsed.instructions);
        }
        if let Some(text) = &rules {
            prompt.push_str("\nProject AGENTS.md:\n");
            prompt.push_str(text);
        }
        Ok(Arc::new(Self {
            config,
            rules,
            restore_session: parsed.restore_session,
            tools,
            prompt,
            timezone: parsed.environment.timezone,
        }))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn project_assembly_applies_policy_and_reuses_unchanged_inputs() {
        let config = Some("version=1\nrestore_session=false\ninstructions='本项目使用中文'\n[policy]\nallow_file_creation=false\n[environment]\ntimezone='UTC'".to_owned());
        let rules = Some("项目约定".to_owned());
        let first = ProjectAssembly::prepare("notes", config.clone(), rules.clone(), None).unwrap();
        assert!(!first.restore_session);
        assert!(first.tools.is_empty());
        assert_eq!(first.timezone.as_deref(), Some("UTC"));
        assert!(first.prompt.contains("本项目使用中文") && first.prompt.contains("项目约定"));
        let second = ProjectAssembly::prepare("notes", config, rules, Some(&first)).unwrap();
        assert!(Arc::ptr_eq(&first, &second));
        let defaults = ProjectAssembly::prepare("notes", None, None, Some(&first)).unwrap();
        assert!(defaults.restore_session && defaults.tools.len() == 1);
        assert!(!defaults.prompt.contains("项目约定"));
    }

    #[test]
    fn project_assembly_rejects_invalid_or_unknown_settings() {
        for config in [
            "version=2",
            "version=1\nscript='x'",
            "garbage",
            "version=1\n[environment]\nPATH='x'",
            "version=1\n[policy]\nallow_file_creation=1",
            "version=1\n[environment]\ntimezone='../a'",
        ] {
            assert!(ProjectAssembly::prepare("p", Some(config.into()), None, None).is_err());
        }
    }
}
