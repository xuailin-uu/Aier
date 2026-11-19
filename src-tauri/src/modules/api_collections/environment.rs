//! Request-scoped substitution. No global cache, recursion or unbounded expansion.
use super::{
    configuration::CollectionKeyValue,
    domain::{error, validate_id, validate_name},
};
use crate::error::AppResult;
use serde::{Deserialize, Serialize};
use specta::Type;
use std::collections::{BTreeMap, HashSet};

pub const GLOBAL_ENVIRONMENT: &str = "00000000-0000-4000-8000-000000000001";
pub const MAX_ENVIRONMENT_BYTES: usize = 2 * 1024 * 1024;
#[derive(Debug, Clone, Copy, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub enum EnvironmentColor {
    Red,
    Orange,
    Yellow,
    Green,
    Blue,
    Cyan,
    Purple,
}
#[derive(Debug, Clone, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct CollectionEnvironment {
    pub id: String,
    pub name: String,
    pub active: bool,
    pub color: Option<EnvironmentColor>,
    pub variables: Vec<CollectionKeyValue>,
}
#[derive(Debug, Clone, Serialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct CollectionPresetVariable {
    pub name: String,
    pub description: String,
    pub example: String,
}
#[derive(Debug, Clone, Serialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct CollectionEnvironmentCatalog {
    pub revision: u32,
    pub sets: Vec<CollectionEnvironment>,
    pub presets: Vec<CollectionPresetVariable>,
}
#[derive(Debug, Clone, Deserialize, Type)]
#[serde(
    tag = "type",
    rename_all = "camelCase",
    rename_all_fields = "camelCase",
    deny_unknown_fields
)]
pub enum CollectionEnvironmentAction {
    Create {
        id: String,
        name: String,
    },
    Copy {
        id: String,
        source_id: String,
    },
    Rename {
        id: String,
        name: String,
    },
    Activate {
        id: String,
        active: bool,
    },
    Highlight {
        id: String,
        color: Option<EnvironmentColor>,
    },
    Delete {
        id: String,
    },
    Save {
        id: String,
        variables: Vec<CollectionKeyValue>,
    },
}
#[derive(Debug, Clone, Deserialize, Type)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct MutateCollectionEnvironmentRequest {
    pub expected_revision: u32,
    pub action: CollectionEnvironmentAction,
}

pub fn validate_environment(set: &CollectionEnvironment) -> AppResult<()> {
    validate_id(&set.id)?;
    validate_name(&set.name)?;
    let mut config = super::configuration::CollectionConfiguration::defaults(
        super::domain::CollectionNodeKind::Collection,
    );
    config.parameters = set.variables.clone();
    super::configuration::validate_configuration(
        super::domain::CollectionNodeKind::Collection,
        &config,
    )?;
    let mut keys = HashSet::new();
    for row in &set.variables {
        if row.key.starts_with('$')
            || row
                .key
                .chars()
                .any(|c| c.is_whitespace() || ['[', ']', '"', '\'', ',', ':'].contains(&c))
            || !keys.insert(&row.key)
        {
            return Err(error(
                "invalid_variable",
                "变量名不能重复、以 $ 开头或包含方括号",
            ));
        }
    }
    Ok(())
}
pub fn presets() -> Vec<CollectionPresetVariable> {
    [
        ("$date", "当前日期，yyyy-MM-dd"),
        ("$datetime", "当前日期时间，yyyy-MM-dd HH:mm:ss"),
        ("$timestamp", "当前毫秒时间戳"),
        ("$timestampInSeconds", "当前秒时间戳"),
        ("$timestampISO", "UTC 的 ISO 格式时间戳"),
        ("$guid", "随机 UUID v4"),
        ("$randomBoolean", "随机布尔值"),
        ("$randomEmail", "随机邮箱"),
        ("$randomInt3", "0～1000 之间的随机整数（含端点）"),
        ("$randomPhoneNumberCN", "随机 11 位中国大陆号码"),
    ]
    .into_iter()
    .map(|(name, description)| CollectionPresetVariable {
        name: name.into(),
        description: description.into(),
        example: builtin(name).unwrap_or_default(),
    })
    .collect()
}
fn builtin(name: &str) -> Option<String> {
    let now = chrono::Local::now();
    let uuid = uuid::Uuid::new_v4();
    let random = u64::from_le_bytes(uuid.as_bytes()[..8].try_into().ok()?);
    Some(match name {
        "$date" => now.format("%Y-%m-%d").to_string(),
        "$datetime" => now.format("%Y-%m-%d %H:%M:%S").to_string(),
        "$timestamp" => now.timestamp_millis().to_string(),
        "$timestampInSeconds" => now.timestamp().to_string(),
        "$timestampISO" => now
            .with_timezone(&chrono::Utc)
            .to_rfc3339_opts(chrono::SecondsFormat::Millis, true),
        "$guid" => uuid.to_string(),
        "$randomBoolean" => (random % 2 == 1).to_string(),
        "$randomEmail" => format!("user{}@example.com", uuid.simple()),
        "$randomInt3" => (random % 1001).to_string(),
        "$randomPhoneNumberCN" => format!(
            "1{}{:09}",
            [3, 5, 6, 7, 8, 9][random as usize % 6],
            random % 1_000_000_000
        ),
        _ => return None,
    })
}
pub fn has_reference(text: &str) -> bool {
    text.contains('[') && text.contains(']')
}
pub fn validate_template_target(text: &str, websocket: bool) -> AppResult<()> {
    if text.len() > 8192 || text.chars().any(char::is_control) {
        return Err(error("invalid_url", "请输入有效的接口地址"));
    }
    if !has_reference(text) {
        super::protocol::validate_target(text, websocket)?;
    }
    Ok(())
}
#[derive(Clone)]
pub struct VariableResolver {
    variables: BTreeMap<String, (String, bool)>,
    generated: BTreeMap<String, String>,
    pub sensitive: HashSet<String>,
    remaining: usize,
}
impl VariableResolver {
    pub fn new(variables: BTreeMap<String, (String, bool)>) -> Self {
        Self {
            variables,
            generated: BTreeMap::new(),
            sensitive: HashSet::new(),
            remaining: 8 * MAX_ENVIRONMENT_BYTES,
        }
    }
    pub fn freeze(mut self) -> AppResult<Self> {
        let rows: Vec<_> = self
            .variables
            .iter()
            .map(|(key, (_, secret))| (key.clone(), *secret))
            .collect();
        let mut resolved = BTreeMap::new();
        let mut bytes = 0;
        for (key, secret) in rows {
            let value = self.resolve(&format!("[{key}]"))?;
            bytes += key.len() + value.len();
            if bytes > MAX_ENVIRONMENT_BYTES {
                return Err(error("variable_limit", "有效环境变量超过 2 MiB"));
            }
            resolved.insert(key, (value, secret));
        }
        self.variables = resolved;
        Ok(self)
    }
    pub fn fresh(&self) -> Self {
        Self::new(self.variables.clone())
    }
    fn track_sensitive(&mut self, value: String) -> AppResult<()> {
        if value.is_empty() || self.sensitive.contains(&value) {
            return Ok(());
        }
        if self.sensitive.len() >= 1200
            || value.len() + self.sensitive.iter().map(String::len).sum::<usize>() > 128 * 1024
        {
            return Err(error("redaction_limit", "敏感值匹配数据超过上限"));
        }
        self.sensitive.insert(value);
        Ok(())
    }
    pub fn seed_sensitive(&mut self) -> AppResult<()> {
        let values: Vec<_> = self
            .variables
            .values()
            .filter(|(_, secret)| *secret)
            .map(|(value, _)| value.clone())
            .collect();
        for value in values {
            let value = self.resolve(&value)?;
            if !value.is_empty() {
                self.track_sensitive(value)?;
            }
        }
        // URLs may echo percent-encoded credentials in paths, keys or query values.
        // Register these forms before constructing the existing bounded matcher.
        let secrets: Vec<_> = self.sensitive.iter().cloned().collect();
        let mut url = reqwest::Url::parse("https://redaction.invalid/")
            .map_err(|_| error("redaction_failed", "无法准备敏感值隐藏"))?;
        for secret in secrets {
            url.set_path(&format!("/{secret}"));
            self.track_sensitive(url.path().trim_start_matches('/').to_owned())?;
            url.query_pairs_mut().clear().append_pair("v", &secret);
            if let Some(encoded) = url.query().and_then(|query| query.strip_prefix("v=")) {
                self.track_sensitive(encoded.to_owned())?;
                self.track_sensitive(encoded.replace('+', "%20"))?;
            }
            if url.set_host(Some(&secret)).is_ok()
                && let Some(host) = url.host_str()
            {
                self.track_sensitive(host.to_owned())?;
            }
        }
        self.sensitive.remove("");
        Ok(())
    }
    pub fn resolve(&mut self, text: &str) -> AppResult<String> {
        self.expand(text, &mut Vec::new())
    }
    fn expand(&mut self, text: &str, stack: &mut Vec<String>) -> AppResult<String> {
        let mut output = String::new();
        let mut rest = text;
        while let Some(start) = rest.find('[') {
            let Some(end) = rest[start + 1..].find(']').map(|n| start + 1 + n) else {
                break;
            };
            let name = &rest[start + 1..end];
            // JSON arrays and Python indexing retain their original meaning.
            if name.is_empty() || name.contains(['[', '\n', '\r', '"', '\'', ',', ':', ' ']) {
                output.push_str(&rest[..start + 1]);
                rest = &rest[start + 1..];
                continue;
            }
            let value = if name.starts_with('$') {
                if !self.generated.contains_key(name) {
                    let value = builtin(name)
                        .ok_or_else(|| error("unknown_variable", "引用了不存在的预设变量"))?;
                    self.generated.insert(name.into(), value);
                }
                self.generated.get(name).cloned().unwrap_or_default()
            } else if let Some((value, secret)) = self.variables.get(name).cloned() {
                if stack.len() >= 16 || stack.iter().any(|key| key == name) {
                    return Err(error("variable_cycle", "环境变量存在循环引用或超过 16 层"));
                }
                stack.push(name.into());
                let expanded = self.expand(&value, stack)?;
                stack.pop();
                if secret && !expanded.is_empty() {
                    self.track_sensitive(expanded.clone())?;
                }
                expanded
            } else {
                // Ordinary arrays/indexing are valid request text. Unknown explicit
                // $ names fail above; unresolved named references remain literal.
                format!("[{name}]")
            };
            output.push_str(&rest[..start]);
            output.push_str(&value);
            rest = &rest[end + 1..];
            if output.len() > MAX_ENVIRONMENT_BYTES {
                return Err(error("variable_limit", "变量展开超过 2 MiB"));
            }
        }
        output.push_str(rest);
        if output.len() > MAX_ENVIRONMENT_BYTES || output.len() > self.remaining {
            return Err(error("variable_limit", "变量展开超过请求预算"));
        }
        self.remaining -= output.len();
        Ok(output)
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn environment_colors_round_trip_and_preserve_legacy_values() {
        for name in ["blue", "cyan", "green", "purple", "red", "orange", "yellow"] {
            let value = serde_json::Value::String(name.into());
            let color: EnvironmentColor = serde_json::from_value(value.clone()).unwrap();
            assert_eq!(serde_json::to_value(color).unwrap(), value);
        }
        assert!(serde_json::from_str::<EnvironmentColor>("\"invalid\"").is_err());
    }

    #[test]
    fn preset_formats_and_bounds() {
        let all = presets();
        assert_eq!(all.len(), 10);
        assert_eq!(all[0].example.len(), 10);
        assert_eq!(all[1].example.len(), 19);
        assert!(all[4].example.ends_with('Z'));
        assert_eq!(
            uuid::Uuid::parse_str(&all[5].example)
                .unwrap()
                .get_version_num(),
            4
        );
        assert!(["true", "false"].contains(&all[6].example.as_str()));
        assert!(all[8].example.parse::<u16>().unwrap() <= 1000);
        assert_eq!(all[9].example.len(), 11);
    }
    #[test]
    fn recursive_variables_are_bounded_and_secret_values_tracked() {
        let mut resolver = VariableResolver::new(BTreeMap::from([
            ("host".into(), ("localhost".into(), false)),
            ("base".into(), ("https://[host]".into(), false)),
            ("token".into(), ("private".into(), true)),
        ]));
        assert_eq!(
            resolver.resolve("[base]/[token]").unwrap(),
            "https://localhost/private"
        );
        assert!(resolver.sensitive.contains("private"));
        let value = resolver.resolve("[$guid]/[$guid]").unwrap();
        let parts: Vec<_> = value.split('/').collect();
        assert_eq!(parts[0], parts[1]);
        let mut cyclic = VariableResolver::new(BTreeMap::from([
            ("a".into(), ("[b]".into(), false)),
            ("b".into(), ("[a]".into(), false)),
        ]));
        assert!(cyclic.resolve("[a]").is_err());
    }
    #[test]
    fn preserves_json_arrays_and_rejects_unknown_presets() {
        let mut resolver = VariableResolver::new(BTreeMap::new());
        assert_eq!(resolver.resolve("[1,2,3]").unwrap(), "[1,2,3]");
        assert!(resolver.resolve("[$unknown]").is_err());
    }
    #[test]
    fn environment_sensitive_budget_is_checked_before_encoding_aliases_grow() {
        let mut resolver = VariableResolver::new(BTreeMap::from([(
            "private".into(),
            ("x".repeat(128 * 1024 + 1), true),
        )]));
        assert_eq!(
            resolver.seed_sensitive().unwrap_err().code,
            "collection.redaction_limit"
        );
        assert!(resolver.sensitive.is_empty());
        let mut encoded = VariableResolver::new(BTreeMap::from([(
            "private".into(),
            ("中".repeat(16000), true),
        )]));
        assert_eq!(
            encoded.seed_sensitive().unwrap_err().code,
            "collection.redaction_limit"
        );
        assert!(encoded.sensitive.iter().map(String::len).sum::<usize>() <= 128 * 1024);
    }
}
