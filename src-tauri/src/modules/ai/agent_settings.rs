//! One validated, user-scoped snapshot per Agent invocation. Never modify process-wide env.
use crate::error::{AppErrorDto, AppResult};
use serde::{Deserialize, Serialize};
use specta::Type;
use std::collections::{BTreeMap, HashSet};

#[derive(Clone, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct AgentEnvironmentEntry {
    pub key: String,
    pub value: String,
    pub description: String,
}

#[derive(Clone, Default, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct AiAgentSettings {
    pub instructions: String,
    #[serde(default)]
    pub render_ui_enabled: bool,
    #[serde(default)]
    pub parameters: BTreeMap<String, u32>,
    pub environment: Vec<AgentEnvironmentEntry>,
    pub light_model_id: Option<String>,
    pub standard_model_id: Option<String>,
    pub advanced_model_id: Option<String>,
}

fn invalid(message: &str) -> AppErrorDto {
    AppErrorDto::new("ai.invalid_agent_settings", message)
}

#[derive(Deserialize)]
struct ParameterSpec {
    default: Option<u32>,
    min: u32,
    max: u32,
    title: String,
}

// Shared with the settings list and the worker. Only deviations are persisted.
static CATALOG: std::sync::LazyLock<Result<BTreeMap<String, ParameterSpec>, serde_json::Error>> =
    std::sync::LazyLock::new(|| {
        serde_json::from_str(include_str!(
            "../../../../agent-runtime/src/runtime-parameters.json"
        ))
    });

#[derive(Clone, Copy, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub(super) struct HostParameters {
    pub task_timeout_s: u32,
    pub model_timeout_s: u32,
    pub slot_timeout_s: u32,
    pub question_timeout_s: u32,
    pub max_question_batches: u32,
    pub project_command_timeout_s: u32,
    pub sandbox_command_timeout_s: u32,
    #[cfg(windows)]
    pub windows_command_timeout_s: u32,
    pub max_active_skills: u32,
    pub mcp_prepare_timeout_s: u32,
    pub dependency_retries: u32,
    pub dependency_timeout_s: u32,
    pub retry_base_ms: u32,
    pub max_recoveries: u32,
    pub max_parallel_reads: u32,
    pub max_parallel_subagents: u32,
    #[serde(default = "unlimited_subagent_count")]
    pub max_subagents: u32,
    pub search_timeout_s: u32,
    pub evidence_threshold_bytes: u32,
    pub search_results: u32,
    pub search_snippet_chars: u32,
}

fn unlimited_subagent_count() -> u32 {
    u32::MAX
}

impl AiAgentSettings {
    pub(super) fn host_parameters(&self) -> AppResult<HostParameters> {
        let catalog = CATALOG.as_ref().map_err(|_| invalid("运行参数目录无效"))?;
        if self.parameters.keys().any(|key| !catalog.contains_key(key)) {
            return Err(invalid("存在不支持的 Agent 运行参数"));
        }
        let mut resolved = BTreeMap::new();
        for (key, spec) in catalog {
            let Some(value) = self.parameters.get(key).copied().or(spec.default) else {
                continue;
            };
            if !(spec.min..=spec.max).contains(&value) {
                return Err(invalid(&format!(
                    "{}应在 {} 到 {} 之间",
                    spec.title, spec.min, spec.max
                )));
            }
            resolved.insert(key.as_str(), value);
        }
        if resolved.get("ADVANCED_TASK_CHARS").zip(resolved.get("STANDARD_TASK_CHARS"))
            .is_some_and(|(advanced, standard)| advanced < standard) {
            return Err(invalid("高级模型长度阈值不能小于标准模型"));
        }
        serde_json::from_value(serde_json::json!(resolved)).map_err(|_| invalid("缺少宿主运行参数"))
    }

    pub(super) fn tiers(&self) -> impl Iterator<Item = (&'static str, &str)> {
        [
            ("light", &self.light_model_id),
            ("standard", &self.standard_model_id),
            ("advanced", &self.advanced_model_id),
        ]
        .into_iter()
        .filter_map(|(tier, id)| Some((tier, id.as_deref()?)))
    }

    pub(crate) fn validate(&self) -> AppResult<()> {
        self.host_parameters()?;
        if self.instructions.encode_utf16().count() > 8192 || self.instructions.contains('\0') {
            return Err(invalid("用户级指令最多 8192 个字符，不能包含空字符"));
        }
        if self
            .tiers()
            .any(|(_, id)| uuid::Uuid::parse_str(id).is_err())
        {
            return Err(invalid("请从对话模型池中选择协作模型"));
        }
        if self.environment.len() > 32 {
            return Err(invalid("最多可配置 32 个环境变量"));
        }
        let mut seen = HashSet::new();
        for (index, item) in self.environment.iter().enumerate() {
            let key = item.key.to_ascii_uppercase();
            let fail = |reason: &str| invalid(&format!("环境变量第 {} 行{}", index + 1, reason));
            if key.is_empty()
                || key.len() > 64
                || key.starts_with(|c: char| c.is_ascii_digit())
                || !key.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_')
            {
                return Err(fail("的键须为 1–64 位字母、数字或下划线，不能以数字开头"));
            }
            if !seen.insert(key.clone()) {
                return Err(fail("的键重复，键名不区分大小写"));
            }
            // Keep the host, interpreter bootstrap and provider secrets out of task settings.
            if matches!(
                key.as_str(),
                "PATH"
                    | "PATHEXT"
                    | "HOME"
                    | "SHELL"
                    | "ENV"
                    | "BASH_ENV"
                    | "IFS"
                    | "COMSPEC"
                    | "SYSTEMROOT"
                    | "WINDIR"
                    | "TEMP"
                    | "TMP"
                    | "TMPDIR"
                    | "USERPROFILE"
                    | "APPDATA"
                    | "LOCALAPPDATA"
                    | "PSMODULEPATH"
                    | "PSHOME"
                    | "PYTHONPATH"
                    | "PYTHONHOME"
                    | "PYTHONSTARTUP"
                    | "NODE_OPTIONS"
                    | "NODE_PATH"
                    | "WSLENV"
                    | "RUBYOPT"
                    | "PERL5OPT"
                    | "SSL_CERT_FILE"
                    | "DOTNET_STARTUP_HOOKS"
            ) || [
                "LD_",
                "DYLD_",
                "TOOLBOX_",
                "TOOLS_DESKTOP_",
                "SKILL_",
                "LANGSMITH_",
                "BASH_FUNC_",
                "GIT_CONFIG",
                "GIT_EXEC",
                "GIT_SSH",
                "GIT_ASKPASS",
                "GIT_DIR",
                "GIT_WORK_TREE",
            ]
            .iter()
            .any(|p| key.starts_with(p))
                || [
                    "KEY",
                    "TOKEN",
                    "SECRET",
                    "PASSWORD",
                    "PASSWD",
                    "CREDENTIAL",
                    "AUTHORIZATION",
                ]
                .iter()
                .any(|p| key.contains(p))
            {
                return Err(fail("不能覆盖系统、执行器或凭据变量"));
            }
            if item.value.encode_utf16().count() > 1024
                || item.value.chars().any(char::is_control)
                || item.description.encode_utf16().count() > 256
                || item.description.chars().any(char::is_control)
            {
                return Err(fail("的值限 1024 字符、描述限 256 字符，均须为单行"));
            }
            if key == "TRACE_TO_LANGSMITH"
                && !matches!(item.value.as_str(), "false" | "0" | "true" | "1")
            {
                return Err(fail("的跟踪开关请填 true 或 false"));
            }
        }
        if self
            .environment
            .iter()
            .map(|e| e.key.len() + e.value.len())
            .sum::<usize>()
            > 16384
        {
            return Err(invalid("环境变量的键和值合计不能超过 16 KiB"));
        }
        Ok(())
    }

    pub(super) fn allow_tracing(&self) -> bool {
        !self.environment.iter().any(|e| {
            e.key.eq_ignore_ascii_case("TRACE_TO_LANGSMITH")
                && matches!(e.value.as_str(), "0" | "false")
        })
    }

    pub(super) fn shell_environment(&self) -> BTreeMap<String, String> {
        self.environment
            .iter()
            .filter(|e| !e.key.eq_ignore_ascii_case("TRACE_TO_LANGSMITH"))
            .map(|e| (e.key.clone(), e.value.clone()))
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn settings(keys: &[&str]) -> AiAgentSettings {
        AiAgentSettings {
            environment: keys
                .iter()
                .map(|key| AgentEnvironmentEntry {
                    key: key.to_string(),
                    value: "hello $USER".into(),
                    description: "local".into(),
                })
                .collect(),
            ..Default::default()
        }
    }

    #[test]
    fn runtime_parameters_are_bounded_and_snapshot_scoped() {
        let mut first = AiAgentSettings::default();
        assert_eq!(first.host_parameters().unwrap().model_timeout_s, 7200);
        let mut next = first.clone();
        next.parameters.insert("MAX_SUBAGENTS".into(), 100);
        next.parameters.insert("MAX_PARALLEL_SUBAGENTS".into(), 50);
        let upper = next.host_parameters().unwrap();
        assert_eq!(
            (upper.max_subagents, upper.max_parallel_subagents),
            (100, 50)
        );
        next.parameters.insert("MODEL_TIMEOUT_S".into(), 720);
        assert_eq!(next.host_parameters().unwrap().model_timeout_s, 720);
        assert_eq!(first.host_parameters().unwrap().model_timeout_s, 7200);
        for (key, spec) in CATALOG.as_ref().unwrap() {
            for endpoint in [spec.min, spec.max] {
                first.parameters.insert("STANDARD_TASK_CHARS".into(), 1);
                first.parameters.insert("ADVANCED_TASK_CHARS".into(), 6000);
                first.parameters.insert(key.clone(), endpoint);
                assert!(first.validate().is_ok(), "{key}={endpoint}");
                first.parameters.clear();
            }
            if spec.min > 0 {
                first.parameters.insert(key.clone(), spec.min - 1);
                assert!(first.validate().is_err(), "{key}");
                first.parameters.clear();
            }
            first.parameters.insert(key.clone(), spec.max + 1);
            assert!(first.validate().is_err(), "{key}");
            first.parameters.clear();
        }
        let mut reversed = first.clone();
        reversed.parameters.insert("STANDARD_TASK_CHARS".into(), 900);
        reversed.parameters.insert("ADVANCED_TASK_CHARS".into(), 42);
        assert!(reversed.validate().is_err());
        for (key, value) in [
            ("UNKNOWN", 2),
            ("MODEL_TIMEOUT_S", 0),
        ] {
            first.parameters.insert(key.into(), value);
            assert!(first.validate().is_err());
            first.parameters.clear();
        }
    }

    #[test]
    fn configured_file_width_roundtrip() {
        let mut current = AiAgentSettings::default();
        let default = current.host_parameters().unwrap().max_parallel_reads;
        assert!((4..=32).contains(&default));
        for width in [1, 2, 4, 8, 16, 32, 0, 33] {
            current
                .parameters
                .insert("MAX_PARALLEL_READS".into(), width);
            if (1..=32).contains(&width) {
                assert_eq!(current.host_parameters().unwrap().max_parallel_reads, width);
            } else {
                assert!(current.host_parameters().is_err());
            }
        }
        current.parameters.clear();
        assert_eq!(
            current.host_parameters().unwrap().max_parallel_reads,
            default
        );
    }

    #[test]
    fn validates_environment_before_launch() {
        for key in [
            "",
            "2ABC",
            "A=B",
            "a b",
            "Path",
            "Node_Options",
            "ld_preload",
            "OPENAI_API_KEY",
            "CI_TOKEN",
            "TOOLBOX_QUERY_DIRECTORY",
            "TRACE_TO_LANGSMITH",
        ] {
            assert!(settings(&[key]).validate().is_err(), "{key}");
        }
        assert!(settings(&["Foo", "FOO"]).validate().is_err());
        let mut valid = settings(&["CI", "TRACE_TO_LANGSMITH"]);
        valid.environment[1].value = "false".into();
        valid.validate().unwrap();
        assert!(!valid.allow_tracing());
        let snapshot = valid.shell_environment();
        valid.environment[0].value = "new".into();
        assert_eq!(snapshot.len(), 1);
        assert_eq!(snapshot["CI"], "hello $USER");
        assert_eq!(valid.shell_environment()["CI"], "new");
        valid.instructions = "x".repeat(8193);
        assert!(valid.validate().is_err());
    }
}
