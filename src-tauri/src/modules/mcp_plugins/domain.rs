use std::collections::{BTreeMap, HashSet};

use serde::{Deserialize, Serialize};
use specta::Type;

use crate::error::{AppErrorDto, AppResult};

pub const MAX_INSTALLED_PLUGINS: usize = 512;
pub const MAX_CAPABILITY_ITEMS: usize = 512;
pub const MAX_CAPABILITY_BYTES: usize = 2 * 1024 * 1024;
pub const MAX_CONFIG_FIELDS: usize = 64;
pub const MAX_FIELD_VALUE_BYTES: usize = 32 * 1024;
pub const MAX_PAGE_SIZE: u16 = 50;
pub(crate) const MAX_STORED_ARGUMENTS: usize = 256;
pub(crate) const MAX_STORED_ENVIRONMENT: usize = 64;
pub(crate) const DOCKER_CONTAINER_PREFIX: &str = "developer-toolbox-mcp-";
pub(crate) const DOCKER_OWNER_LABEL: &str = "com.developer-toolbox.owner=developer-toolbox";
const MAX_STORED_SECRETS_BYTES: usize = 256 * 1024;

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(crate) struct StoredInstallSpec {
    pub schema_version: u16,
    pub fields: Vec<McpConfigField>,
    pub transport: McpTransportKind,
    pub launch: StoredLaunchSpec,
    pub oauth_supported: bool,
    #[serde(default, skip_serializing_if = "McpAgentTimeouts::is_default")]
    pub agent_timeouts: McpAgentTimeouts,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(crate) struct McpAgentTimeouts {
    pub startup_seconds: Option<std::num::NonZeroU32>,
    pub call_seconds: Option<std::num::NonZeroU32>,
}

impl McpAgentTimeouts {
    fn is_default(&self) -> bool { *self == Self::default() }

    pub fn startup(self) -> std::time::Duration {
        std::time::Duration::from_secs(self.startup_seconds.map_or(30, std::num::NonZeroU32::get).into())
    }

    pub fn call(self) -> std::time::Duration {
        std::time::Duration::from_secs(self.call_seconds.map_or(60, std::num::NonZeroU32::get).into())
    }
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(crate) struct StoredArgument {
    pub value: String,
    #[serde(default)]
    pub include_if: Vec<String>,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(crate) struct StoredHeader {
    pub value: String,
    #[serde(default)]
    pub include_if: Vec<String>,
}

impl StoredArgument {
    pub(crate) fn literal(value: impl Into<String>) -> Self {
        Self {
            value: value.into(),
            include_if: Vec::new(),
        }
    }
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(tag = "type", rename_all = "camelCase", deny_unknown_fields)]
pub(crate) enum StoredLaunchSpec {
    Remote {
        url: String,
        headers: BTreeMap<String, StoredHeader>,
    },
    Stdio {
        command: String,
        args: Vec<StoredArgument>,
        environment: BTreeMap<String, String>,
        working_directory: Option<String>,
        #[serde(default)]
        cleanup: Option<StoredCleanupSpec>,
    },
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(tag = "type", rename_all = "camelCase", deny_unknown_fields)]
pub(crate) enum StoredCleanupSpec {
    DockerContainer { command: String, name: String },
}

impl StoredInstallSpec {
    pub(crate) fn validate(
        &self,
        install_kind: McpInstallKind,
        transport: McpTransportKind,
        config: &BTreeMap<String, String>,
        secrets: &BTreeMap<String, String>,
    ) -> AppResult<()> {
        if self.schema_version != 1
            || self.transport != transport
            || self.fields.len() > MAX_CONFIG_FIELDS
        {
            return Err(invalid_stored_data());
        }

        let mut field_ids = HashSet::with_capacity(self.fields.len());
        for field in &self.fields {
            validate_stored_field(field)?;
            if !field_ids.insert(field.id.as_str()) {
                return Err(invalid_stored_data());
            }
        }

        let templates = match &self.launch {
            StoredLaunchSpec::Remote { url, headers } => {
                if install_kind != McpInstallKind::Remote
                    || !matches!(
                        transport,
                        McpTransportKind::StreamableHttp | McpTransportKind::LegacySse
                    )
                    || url.len() > 4096
                    || headers.len() > MAX_CONFIG_FIELDS
                {
                    return Err(invalid_stored_data());
                }
                let mut templates = vec![url.as_str()];
                templates.extend(headers.values().map(|header| header.value.as_str()));
                let mut normalized_header_names = HashSet::with_capacity(headers.len());
                for (name, header) in headers {
                    let normalized_name = name.to_ascii_lowercase();
                    let referenced_fields = self
                        .fields
                        .iter()
                        .filter(|field| header.value.contains(&format!("{{{}}}", field.id)))
                        .collect::<Vec<_>>();
                    let unique_conditions = header
                        .include_if
                        .iter()
                        .map(String::as_str)
                        .collect::<HashSet<_>>();
                    if name.len() > 128
                        || name.parse::<http::HeaderName>().is_err()
                        || is_reserved_remote_header(&normalized_name)
                        || !normalized_header_names.insert(normalized_name.clone())
                        || header.include_if.len() > MAX_CONFIG_FIELDS
                        || header
                            .include_if
                            .iter()
                            .any(|id| !field_ids.contains(id.as_str()))
                        || unique_conditions.len() != header.include_if.len()
                        || referenced_fields.len() != header.include_if.len()
                        || referenced_fields
                            .iter()
                            .any(|field| !unique_conditions.contains(field.id.as_str()))
                        || (normalized_name == "authorization"
                            && (referenced_fields.is_empty()
                                || referenced_fields.iter().any(|field| !field.secret)))
                    {
                        return Err(invalid_stored_data());
                    }
                    let rendered = render_stored_template(&header.value, &field_ids, "example")?;
                    if rendered.parse::<http::HeaderValue>().is_err() {
                        return Err(invalid_stored_data());
                    }
                }
                let sample = render_stored_template(url, &field_ids, "example")?;
                let parsed = reqwest::Url::parse(&sample).map_err(|_| invalid_stored_data())?;
                if parsed.scheme() != "https"
                    || parsed.host_str().is_none()
                    || !parsed.username().is_empty()
                    || parsed.password().is_some()
                    || parsed.fragment().is_some()
                {
                    return Err(invalid_stored_data());
                }
                templates
            }
            StoredLaunchSpec::Stdio {
                command,
                args,
                environment,
                working_directory,
                cleanup,
            } => {
                if install_kind == McpInstallKind::Remote
                    || transport != McpTransportKind::Stdio
                    || command.is_empty()
                    || command.len() > 32 * 1024
                    || command.contains('\0')
                    || args.len() > MAX_STORED_ARGUMENTS
                    || environment.len() > MAX_STORED_ENVIRONMENT
                    || working_directory.as_ref().is_some_and(|value| {
                        value.is_empty() || value.len() > 32 * 1024 || value.contains('\0')
                    })
                {
                    return Err(invalid_stored_data());
                }
                if let Some(StoredCleanupSpec::DockerContainer {
                    command: cleanup_command,
                    name,
                }) = cleanup
                    && (install_kind != McpInstallKind::Docker
                        || cleanup_command != command
                        || !valid_docker_container_name(name))
                {
                    return Err(invalid_stored_data());
                }
                if install_kind == McpInstallKind::Docker && cleanup.is_none() {
                    return Err(invalid_stored_data());
                }
                if install_kind == McpInstallKind::Docker
                    && (working_directory.is_some()
                        || !valid_stored_docker_arguments(args, environment, cleanup))
                {
                    return Err(invalid_stored_data());
                }
                let mut templates = Vec::with_capacity(args.len() + environment.len());
                for argument in args {
                    if argument.value.len() > 4096
                        || argument.value.contains('\0')
                        || argument.include_if.len() > MAX_CONFIG_FIELDS
                        || argument
                            .include_if
                            .iter()
                            .any(|id| !field_ids.contains(id.as_str()))
                    {
                        return Err(invalid_stored_data());
                    }
                    templates.push(argument.value.as_str());
                }
                for (name, value) in environment {
                    if name.is_empty()
                        || name.len() > 128
                        || name.contains('=')
                        || !name
                            .chars()
                            .all(|character| character.is_ascii_alphanumeric() || character == '_')
                        || value.len() > MAX_FIELD_VALUE_BYTES
                        || value.contains('\0')
                    {
                        return Err(invalid_stored_data());
                    }
                    templates.push(value.as_str());
                }
                templates
            }
        };
        for template in templates {
            render_stored_template(template, &field_ids, "example")?;
        }

        if serde_json::to_vec(secrets)
            .map(|value| value.len() > MAX_STORED_SECRETS_BYTES)
            .unwrap_or(true)
            || secrets.iter().any(|(id, value)| {
                value.len() > MAX_STORED_SECRETS_BYTES
                    || (!field_ids.contains(id.as_str())
                        && !is_reserved_oauth_secret(id, self.oauth_supported))
            })
        {
            return Err(invalid_stored_data());
        }
        if self.oauth_supported && install_kind != McpInstallKind::Remote {
            return Err(invalid_stored_data());
        }

        let (normalized_config, _) = validate_values(&self.fields, config, Some(secrets))
            .map_err(|_| invalid_stored_data())?;
        if normalized_config != *config
            || config.keys().any(|id| {
                self.fields
                    .iter()
                    .find(|field| field.id == *id)
                    .is_some_and(|field| field.secret)
            })
        {
            return Err(invalid_stored_data());
        }
        Ok(())
    }
}

pub(crate) fn is_reserved_remote_header(name: &str) -> bool {
    matches!(
        name,
        "host"
            | "accept"
            | "content-type"
            | "content-length"
            | "connection"
            | "transfer-encoding"
            | "proxy-authorization"
            | "proxy-connection"
            | "upgrade"
            | "te"
            | "mcp-session-id"
            | "mcp-protocol-version"
            | "last-event-id"
    )
}

fn valid_docker_container_name(value: &str) -> bool {
    value
        .strip_prefix(DOCKER_CONTAINER_PREFIX)
        .is_some_and(|id| uuid::Uuid::parse_str(id).is_ok())
}

fn valid_stored_docker_arguments(
    args: &[StoredArgument],
    environment: &BTreeMap<String, String>,
    cleanup: &Option<StoredCleanupSpec>,
) -> bool {
    let Some(StoredCleanupSpec::DockerContainer { name, .. }) = cleanup else {
        return false;
    };
    let plugin_id = match name.strip_prefix(DOCKER_CONTAINER_PREFIX) {
        Some(value) => value,
        None => return false,
    };
    let fixed = [
        "run",
        "--rm",
        "-i",
        "--name",
        name.as_str(),
        "--stop-timeout",
        "2",
        "--label",
        DOCKER_OWNER_LABEL,
        "--label",
    ];
    if args.len() < fixed.len() + 2
        || args[..fixed.len()]
            .iter()
            .zip(fixed)
            .any(|(argument, expected)| {
                !argument.include_if.is_empty() || argument.value != expected
            })
    {
        return false;
    }
    let plugin_label = format!("com.developer-toolbox.mcp-plugin={plugin_id}");
    if !args[fixed.len()].include_if.is_empty() || args[fixed.len()].value != plugin_label {
        return false;
    }

    let mut index = fixed.len() + 1;
    let mut environment_names = HashSet::with_capacity(environment.len());
    while index + 1 < args.len() && args[index].value == "-e" {
        if !args[index].include_if.is_empty() || !args[index + 1].include_if.is_empty() {
            return false;
        }
        let name = args[index + 1].value.as_str();
        if !environment.contains_key(name) || !environment_names.insert(name) {
            return false;
        }
        index += 2;
    }
    if environment_names.len() != environment.len() || index >= args.len() {
        return false;
    }
    let image = &args[index];
    if !image.include_if.is_empty() || !valid_docker_digest(&image.value) {
        return false;
    }
    true
}

fn valid_docker_digest(value: &str) -> bool {
    value
        .rsplit_once("@sha256:")
        .is_some_and(|(image, digest)| {
            !image.is_empty()
                && digest.len() == 64
                && digest.bytes().all(|byte| byte.is_ascii_hexdigit())
        })
}

fn validate_stored_field(field: &McpConfigField) -> AppResult<()> {
    if field.id.is_empty()
        || field.id.starts_with("__oauth_")
        || field.id.len() > 128
        || !field.id.chars().all(|character| {
            character.is_ascii_alphanumeric() || matches!(character, '_' | '-' | '.')
        })
        || field.label.is_empty()
        || field.label.len() > 256
        || field.label.chars().any(char::is_control)
        || field
            .description
            .as_ref()
            .is_some_and(|value| value.len() > 4096)
        || field
            .placeholder
            .as_ref()
            .is_some_and(|value| value.len() > 4096 || value.chars().any(char::is_control))
        || field.choices.len() > 64
        || field.choices.iter().any(|choice| {
            choice.is_empty() || choice.len() > 4096 || choice.chars().any(char::is_control)
        })
        || (field.kind == McpConfigFieldKind::Choice && field.choices.is_empty())
        || (field.kind == McpConfigFieldKind::Secret && !field.secret)
        || (field.kind == McpConfigFieldKind::Path) != field.path_kind.is_some()
        || (field.secret && field.default_value.is_some())
    {
        return Err(invalid_stored_data());
    }
    if let Some(value) = field.default_value.as_deref() {
        validate_typed_value(field, value).map_err(|_| invalid_stored_data())?;
    }
    Ok(())
}

fn render_stored_template(
    template: &str,
    field_ids: &HashSet<&str>,
    replacement: &str,
) -> AppResult<String> {
    if template.len() > MAX_FIELD_VALUE_BYTES || template.contains('\0') {
        return Err(invalid_stored_data());
    }
    let mut rendered = template.to_owned();
    let mut rest = template;
    while let Some(start) = rest.find('{') {
        let after = &rest[start + 1..];
        let Some(end) = after.find('}') else {
            return Err(invalid_stored_data());
        };
        let id = &after[..end];
        if !field_ids.contains(id) {
            return Err(invalid_stored_data());
        }
        rendered = rendered.replace(&format!("{{{id}}}"), replacement);
        rest = &after[end + 1..];
    }
    if rest.contains('}') {
        return Err(invalid_stored_data());
    }
    Ok(rendered)
}

fn is_reserved_oauth_secret(id: &str, oauth_supported: bool) -> bool {
    oauth_supported
        && matches!(
            id,
            "__oauth_client_id"
                | "__oauth_token_response"
                | "__oauth_access_token"
                | "__oauth_obtained_at"
        )
}

#[derive(Clone, Copy, Debug, Deserialize, PartialEq, Eq, Serialize, Type)]
#[serde(rename_all = "camelCase")]
pub enum McpPluginSource {
    OfficialRegistry,
    Curated,
    LobeHub,
    Direct,
}

impl McpPluginSource {
    pub(crate) fn storage_key(self) -> &'static str {
        match self {
            Self::OfficialRegistry => "officialRegistry",
            Self::Curated => "curated",
            Self::LobeHub => "lobeHub",
            Self::Direct => "direct",
        }
    }

    pub(crate) fn from_storage(value: &str) -> AppResult<Self> {
        match value {
            "officialRegistry" => Ok(Self::OfficialRegistry),
            "curated" => Ok(Self::Curated),
            "lobeHub" => Ok(Self::LobeHub),
            "direct" => Ok(Self::Direct),
            _ => Err(invalid_stored_data()),
        }
    }
}

#[derive(Clone, Copy, Debug, Deserialize, PartialEq, Eq, Serialize, Type)]
#[serde(rename_all = "camelCase")]
pub enum McpInstallKind {
    Remote,
    Npm,
    Mcpb,
    Docker,
}

impl McpInstallKind {
    pub(crate) fn storage_key(self) -> &'static str {
        match self {
            Self::Remote => "remote",
            Self::Npm => "npm",
            Self::Mcpb => "mcpb",
            Self::Docker => "docker",
        }
    }

    pub(crate) fn from_storage(value: &str) -> AppResult<Self> {
        match value {
            "remote" => Ok(Self::Remote),
            "npm" => Ok(Self::Npm),
            "mcpb" => Ok(Self::Mcpb),
            "docker" => Ok(Self::Docker),
            _ => Err(invalid_stored_data()),
        }
    }
}

#[derive(Clone, Copy, Debug, Deserialize, PartialEq, Eq, Serialize, Type)]
#[serde(rename_all = "camelCase")]
pub enum McpTransportKind {
    StreamableHttp,
    LegacySse,
    Stdio,
}

impl McpTransportKind {
    pub(crate) fn storage_key(self) -> &'static str {
        match self {
            Self::StreamableHttp => "streamableHttp",
            Self::LegacySse => "legacySse",
            Self::Stdio => "stdio",
        }
    }

    pub(crate) fn from_storage(value: &str) -> AppResult<Self> {
        match value {
            "streamableHttp" => Ok(Self::StreamableHttp),
            "legacySse" => Ok(Self::LegacySse),
            "stdio" => Ok(Self::Stdio),
            _ => Err(invalid_stored_data()),
        }
    }
}

#[derive(Clone, Copy, Debug, Deserialize, PartialEq, Eq, Serialize, Type)]
#[serde(rename_all = "camelCase")]
pub enum McpConfigFieldKind {
    Text,
    Secret,
    Path,
    Number,
    Boolean,
    Choice,
}

#[derive(Clone, Debug, Deserialize, PartialEq, Eq, Serialize, Type)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct McpConfigField {
    pub id: String,
    pub label: String,
    pub description: Option<String>,
    pub kind: McpConfigFieldKind,
    pub path_kind: Option<McpPluginPathKind>,
    pub required: bool,
    pub secret: bool,
    pub advanced: bool,
    pub default_value: Option<String>,
    pub placeholder: Option<String>,
    #[serde(default)]
    pub choices: Vec<String>,
}

#[derive(Clone, Debug, Deserialize, Serialize, Type)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct McpInstallOption {
    pub id: String,
    pub label: String,
    pub install_kind: McpInstallKind,
    pub transport: McpTransportKind,
    pub version: String,
    pub recommended: bool,
    pub compatibility_mode: bool,
    pub oauth_supported: bool,
    #[serde(default)]
    pub fields: Vec<McpConfigField>,
}

#[derive(Clone, Debug, Deserialize, Serialize, Type)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct McpInstallPlan {
    pub plan_id: String,
    #[serde(default)]
    pub website_url: Option<String>,
    pub market_identifier: String,
    pub canonical_name: String,
    pub name: String,
    pub description: String,
    pub icon: Option<String>,
    pub source: McpPluginSource,
    pub repository_url: Option<String>,
    pub expires_at: String,
    pub existing_plugin_id: Option<String>,
    #[serde(default)]
    pub options: Vec<McpInstallOption>,
}

#[derive(Clone, Debug, Deserialize, Serialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct PrepareMcpPluginInstallRequest {
    pub owner_id: String,
    #[serde(flatten)]
    pub target: McpInstallTarget,
}

#[derive(Clone, Debug, Deserialize, Serialize, Type)]
#[serde(untagged, rename_all_fields = "camelCase", deny_unknown_fields)]
pub enum McpInstallTarget {
    Market {
        market_identifier: String,
        #[serde(default)]
        manual: Option<ManualMcpInstallRequest>,
    },
    Registry {
        registry_name: String,
    },
    Manifest {
        manifest_url: String,
    },
    Direct {
        direct: ManualMcpInstallRequest,
    },
}

#[derive(Clone, Debug, Deserialize, Serialize, Type)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct ManualMcpInstallRequest {
    pub display_name: String,
    pub config: ManualMcpInstallConfig,
}

#[derive(Clone, Debug, Deserialize, Serialize, Type)]
#[serde(
    tag = "type",
    rename_all = "camelCase",
    rename_all_fields = "camelCase",
    deny_unknown_fields
)]
pub enum ManualMcpInstallConfig {
    Npm {
        package: String,
        version: String,
        #[serde(default)]
        entry: Option<String>,
        args: Vec<String>,
        environment_names: Vec<String>,
    },
    Remote {
        url: String,
        transport: McpTransportKind,
        header_names: Vec<String>,
    },
}

#[derive(Clone, Debug, Deserialize, Serialize, Type)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct InstallMcpPluginRequest {
    pub owner_id: String,
    pub plan_id: String,
    pub option_id: String,
    #[serde(default)]
    pub values: BTreeMap<String, String>,
}

#[derive(Clone, Copy, Debug, Deserialize, PartialEq, Eq, Serialize, Type)]
#[serde(rename_all = "camelCase")]
pub enum McpPluginTestStatus {
    Untested,
    Healthy,
    Failed,
    AuthRequired,
}

impl McpPluginTestStatus {
    pub(crate) fn storage_key(self) -> &'static str {
        match self {
            Self::Untested => "untested",
            Self::Healthy => "healthy",
            Self::Failed => "failed",
            Self::AuthRequired => "authRequired",
        }
    }

    pub(crate) fn from_storage(value: &str) -> AppResult<Self> {
        match value {
            "untested" => Ok(Self::Untested),
            "healthy" => Ok(Self::Healthy),
            "failed" => Ok(Self::Failed),
            "authRequired" => Ok(Self::AuthRequired),
            _ => Err(invalid_stored_data()),
        }
    }
}

#[derive(Clone, Debug, Default, Deserialize, Serialize, Type)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct McpCapabilitySnapshot {
    #[serde(default)]
    pub tools: Vec<McpCapabilityItem>,
    #[serde(default)]
    pub prompts: Vec<McpCapabilityItem>,
    #[serde(default)]
    pub resources: Vec<McpCapabilityItem>,
    #[serde(default)]
    pub resource_templates: Vec<McpCapabilityItem>,
}

impl McpCapabilitySnapshot {
    pub fn total(&self) -> usize {
        self.tools.len() + self.prompts.len() + self.resources.len() + self.resource_templates.len()
    }

    pub fn validate(&self) -> AppResult<()> {
        if self.total() > MAX_CAPABILITY_ITEMS
            || self
                .tools
                .iter()
                .chain(&self.prompts)
                .chain(&self.resources)
                .chain(&self.resource_templates)
                .any(|item| {
                    item.name.is_empty()
                        || item.name.chars().count() > 512
                        || item
                            .description
                            .as_ref()
                            .is_some_and(|value| value.chars().count() > 4096)
                        || item
                            .uri
                            .as_ref()
                            .is_some_and(|value| value.chars().count() > 4096)
                })
            || serde_json::to_vec(self)
                .map(|value| value.len() > MAX_CAPABILITY_BYTES)
                .unwrap_or(true)
        {
            return Err(AppErrorDto::new(
                "mcp_plugin.capability_limit",
                "MCP 服务公布的能力数量或大小超过安全上限",
            ));
        }
        Ok(())
    }
}

#[derive(Clone, Debug, Deserialize, Serialize, Type)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct McpCapabilityItem {
    pub name: String,
    pub description: Option<String>,
    pub uri: Option<String>,
}

#[derive(Clone, Debug, Deserialize, Serialize, Type)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct McpPluginTestResult {
    pub status: McpPluginTestStatus,
    pub tested_at: String,
    pub latency_ms: u64,
    pub server_name: Option<String>,
    pub server_version: Option<String>,
    pub protocol_version: Option<String>,
    pub warning: Option<String>,
    pub error_code: Option<String>,
    pub error_message: Option<String>,
    pub capabilities: McpCapabilitySnapshot,
}

#[derive(Clone, Debug, Deserialize, Serialize, Type)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct McpPluginSummary {
    pub id: String,
    pub market_identifier: String,
    pub canonical_name: String,
    pub name: String,
    pub description: String,
    pub icon: Option<String>,
    pub source: McpPluginSource,
    pub version: String,
    pub install_kind: McpInstallKind,
    pub transport: McpTransportKind,
    pub enabled: bool,
    pub test_status: McpPluginTestStatus,
    pub last_tested_at: Option<String>,
    pub last_latency_ms: Option<u64>,
    pub tool_count: u16,
    pub prompt_count: u16,
    pub resource_count: u16,
    pub resource_template_count: u16,
    pub installed_at: String,
    pub updated_at: String,
}

#[derive(Clone, Debug, Deserialize, Serialize, Type)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct McpPluginDetail {
    pub market_detail_identifier: Option<String>,
    #[serde(flatten)]
    pub summary: McpPluginSummary,
    pub repository_url: Option<String>,
    pub server_name: Option<String>,
    pub server_version: Option<String>,
    pub protocol_version: Option<String>,
    pub last_error_code: Option<String>,
    pub last_error_message: Option<String>,
    pub artifact_installed: bool,
    pub oauth_supported: bool,
    pub oauth_configured: bool,
    pub fields: Vec<McpConfigField>,
    pub values: BTreeMap<String, String>,
    pub secret_configured: BTreeMap<String, bool>,
    pub secret_previews: BTreeMap<String, String>,
    pub capabilities: McpCapabilitySnapshot,
}

#[derive(Clone, Copy, Debug, Deserialize, PartialEq, Eq, Serialize, Type)]
#[serde(rename_all = "camelCase")]
pub enum McpPluginListFilter {
    All,
    Enabled,
    Disabled,
    Failed,
    Local,
    Remote,
}

#[derive(Clone, Debug, Deserialize, Serialize, Type)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct ListMcpPluginsRequest {
    pub query: Option<String>,
    pub filter: McpPluginListFilter,
    pub page: u16,
    pub page_size: u16,
}

#[derive(Clone, Debug, Deserialize, Serialize, Type)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct McpPluginPage {
    pub items: Vec<McpPluginSummary>,
    pub current_page: u16,
    pub page_size: u16,
    pub total_count: u16,
    pub total_pages: u16,
}

#[derive(Clone, Debug, Deserialize, Serialize, Type)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct McpPluginIdRequest {
    pub plugin_id: String,
}

#[derive(Clone, Debug, Deserialize, Serialize, Type)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct McpPluginOperationRequest {
    pub owner_id: String,
    pub plugin_id: String,
}

#[derive(Clone, Debug, Deserialize, Serialize, Type)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct UpdateMcpPluginRequest {
    pub owner_id: String,
    pub plugin_id: String,
    #[serde(default)]
    pub values: BTreeMap<String, String>,
}

#[derive(Clone, Debug, Deserialize, Serialize, Type)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct SetMcpPluginEnabledRequest {
    pub owner_id: String,
    pub plugin_id: String,
    pub enabled: bool,
}

#[derive(Clone, Debug, Deserialize, Serialize, Type)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct AuthorizeMcpPluginRequest {
    pub owner_id: String,
    pub plugin_id: String,
    #[serde(default)]
    pub client_id: Option<String>,
}

#[derive(Clone, Serialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct McpAuthorizationLink {
    pub url: String,
    pub opened: bool,
}

#[derive(Clone, Debug, Deserialize, Serialize, Type)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct SelectMcpPluginPathRequest {
    pub owner_id: String,
    pub kind: McpPluginPathKind,
}

#[derive(Clone, Copy, Debug, Deserialize, PartialEq, Eq, Serialize, Type)]
#[serde(rename_all = "camelCase")]
pub enum McpPluginPathKind {
    File,
    Directory,
}

#[derive(Clone, Debug, Deserialize, Serialize, Type)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct PreviewUninstallMcpPluginRequest {
    pub plugin_id: String,
}

#[derive(Clone, Debug, Deserialize, Serialize, Type)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct McpPluginUninstallPreview {
    pub plugin_id: String,
    pub name: String,
    pub removes_local_artifact: bool,
    pub confirmation_token: String,
}

#[derive(Clone, Debug, Deserialize, Serialize, Type)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct UninstallMcpPluginRequest {
    pub owner_id: String,
    pub plugin_id: String,
    pub confirmation_token: String,
}

pub fn validate_owner(value: &str) -> AppResult<()> {
    validate_id(value, "ownerId")
}

pub fn validate_plugin_id(value: &str) -> AppResult<()> {
    validate_id(value, "pluginId")
}

pub fn mask_secret_preview(value: &str) -> String {
    let characters = value.chars().collect::<Vec<_>>();
    if characters.len() <= 10 {
        return "******".to_string();
    }
    let prefix = characters.iter().take(6).collect::<String>();
    let suffix = characters
        .iter()
        .skip(characters.len() - 4)
        .collect::<String>();
    format!("{prefix}******{suffix}")
}

pub fn validate_values(
    fields: &[McpConfigField],
    values: &BTreeMap<String, String>,
    previous_secrets: Option<&BTreeMap<String, String>>,
) -> AppResult<(BTreeMap<String, String>, BTreeMap<String, String>)> {
    if fields.len() > MAX_CONFIG_FIELDS || values.len() > MAX_CONFIG_FIELDS {
        return Err(invalid_request("配置字段超过允许数量"));
    }
    let known: std::collections::HashMap<_, _> = fields
        .iter()
        .map(|field| (field.id.as_str(), field))
        .collect();
    if values.keys().any(|key| !known.contains_key(key.as_str())) {
        return Err(invalid_request("配置包含清单未声明的字段"));
    }
    let mut plain = BTreeMap::new();
    let mut secrets = previous_secrets.cloned().unwrap_or_default();
    for field in fields {
        let supplied = values
            .get(&field.id)
            .map(|value| value.trim())
            .unwrap_or("");
        let effective = if supplied.is_empty() {
            field.default_value.as_deref().unwrap_or("")
        } else {
            supplied
        };
        if effective.len() > MAX_FIELD_VALUE_BYTES || effective.chars().any(char::is_control) {
            return Err(invalid_request("配置值无效").with_field(field.id.clone()));
        }
        validate_typed_value(field, effective)?;
        if field.required
            && effective.is_empty()
            && !(field.secret
                && secrets
                    .get(&field.id)
                    .is_some_and(|value| !value.is_empty()))
        {
            return Err(invalid_request("请填写必填配置").with_field(field.id.clone()));
        }
        if field.secret {
            let is_unchanged_preview = previous_secrets
                .and_then(|previous| previous.get(&field.id))
                .is_some_and(|previous| mask_secret_preview(previous) == supplied);
            if !supplied.is_empty() && !is_unchanged_preview {
                secrets.insert(field.id.clone(), supplied.to_owned());
            }
        } else {
            plain.insert(field.id.clone(), effective.to_owned());
        }
    }
    Ok((plain, secrets))
}

fn validate_typed_value(field: &McpConfigField, value: &str) -> AppResult<()> {
    if value.is_empty() {
        return Ok(());
    }
    let valid = match field.kind {
        McpConfigFieldKind::Number => value.parse::<f64>().is_ok_and(|number| number.is_finite()),
        McpConfigFieldKind::Boolean => matches!(value, "true" | "false"),
        McpConfigFieldKind::Choice => field.choices.iter().any(|choice| choice == value),
        McpConfigFieldKind::Text | McpConfigFieldKind::Secret | McpConfigFieldKind::Path => true,
    };
    if valid {
        Ok(())
    } else {
        Err(invalid_request("配置值格式无效").with_field(field.id.clone()))
    }
}

fn validate_id(value: &str, field: &'static str) -> AppResult<()> {
    if value.is_empty()
        || value.len() > 128
        || value.chars().any(char::is_control)
        || !value
            .chars()
            .all(|character| character.is_ascii_alphanumeric() || "-_.:".contains(character))
    {
        return Err(invalid_request("请求标识无效").with_field(field));
    }
    Ok(())
}

pub fn invalid_request(message: &'static str) -> AppErrorDto {
    AppErrorDto::new("mcp_plugin.invalid_request", message)
}

pub fn invalid_stored_data() -> AppErrorDto {
    AppErrorDto::new(
        "mcp_plugin.invalid_stored_data",
        "已保存的 MCP 插件数据无效",
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    fn required_secret() -> McpConfigField {
        McpConfigField {
            id: "TOKEN".into(),
            label: "Token".into(),
            description: None,
            kind: McpConfigFieldKind::Secret,
            path_kind: None,
            required: true,
            secret: true,
            advanced: false,
            default_value: None,
            placeholder: None,
            choices: vec![],
        }
    }

    #[test]
    fn update_can_keep_a_previously_saved_secret() {
        let previous = BTreeMap::from([("TOKEN".into(), "existing".into())]);
        let (_, secrets) = validate_values(&[required_secret()], &BTreeMap::new(), Some(&previous))
            .expect("saved secret satisfies required field");
        assert_eq!(secrets.get("TOKEN").map(String::as_str), Some("existing"));

        let preview = BTreeMap::from([("TOKEN".into(), "******".into())]);
        let (_, secrets) = validate_values(&[required_secret()], &preview, Some(&previous))
            .expect("masked preview must not replace the saved secret");
        assert_eq!(secrets.get("TOKEN").map(String::as_str), Some("existing"));
    }

    #[test]
    fn secret_previews_keep_only_the_allowed_prefix_and_suffix() {
        assert_eq!(
            mask_secret_preview("sk-project-secret-value-8X2a"),
            "sk-pro******8X2a"
        );
        assert_eq!(mask_secret_preview("short"), "******");
        assert_eq!(mask_secret_preview("1234567890"), "******");
    }

    #[test]
    fn unknown_and_missing_fields_are_rejected() {
        let unknown = BTreeMap::from([("COMMAND".into(), "powershell".into())]);
        assert!(validate_values(&[required_secret()], &unknown, None).is_err());
        assert!(validate_values(&[required_secret()], &BTreeMap::new(), None).is_err());
    }

    #[test]
    fn typed_values_are_validated_before_install_or_update() {
        let fields = [
            McpConfigField {
                id: "mode".into(),
                label: "Mode".into(),
                description: None,
                kind: McpConfigFieldKind::Choice,
                path_kind: None,
                required: true,
                secret: false,
                advanced: false,
                default_value: Some("safe".into()),
                placeholder: None,
                choices: vec!["safe".into(), "fast".into()],
            },
            McpConfigField {
                id: "count".into(),
                label: "Count".into(),
                description: None,
                kind: McpConfigFieldKind::Number,
                path_kind: None,
                required: false,
                secret: false,
                advanced: true,
                default_value: None,
                placeholder: None,
                choices: Vec::new(),
            },
        ];
        assert!(
            validate_values(
                &fields,
                &BTreeMap::from([("mode".into(), "unsafe".into())]),
                None,
            )
            .is_err()
        );
        assert!(
            validate_values(
                &fields,
                &BTreeMap::from([
                    ("mode".into(), "safe".into()),
                    ("count".into(), "NaN".into()),
                ]),
                None,
            )
            .is_err()
        );
    }

    #[test]
    fn stored_specs_reject_unknown_templates_and_transport_mismatches() {
        let fields = vec![required_secret()];
        let secrets = BTreeMap::from([("TOKEN".into(), "secret".into())]);
        let spec = StoredInstallSpec {
            agent_timeouts: Default::default(),
            schema_version: 1,
            fields,
            transport: McpTransportKind::StreamableHttp,
            launch: StoredLaunchSpec::Remote {
                url: "https://mcp.example.com/{tenant}".into(),
                headers: BTreeMap::from([(
                    "Authorization".into(),
                    StoredHeader {
                        value: "Bearer {TOKEN}".into(),
                        include_if: vec!["TOKEN".into()],
                    },
                )]),
            },
            oauth_supported: false,
        };
        assert!(
            spec.validate(
                McpInstallKind::Remote,
                McpTransportKind::StreamableHttp,
                &BTreeMap::new(),
                &secrets,
            )
            .is_err()
        );

        let mut fixed = spec;
        fixed.launch = StoredLaunchSpec::Remote {
            url: "https://mcp.example.com/mcp".into(),
            headers: BTreeMap::from([(
                "Authorization".into(),
                StoredHeader {
                    value: "Bearer {TOKEN}".into(),
                    include_if: vec!["TOKEN".into()],
                },
            )]),
        };
        assert!(
            fixed
                .validate(
                    McpInstallKind::Remote,
                    McpTransportKind::StreamableHttp,
                    &BTreeMap::new(),
                    &secrets,
                )
                .is_ok()
        );
        assert!(
            fixed
                .validate(
                    McpInstallKind::Npm,
                    McpTransportKind::StreamableHttp,
                    &BTreeMap::new(),
                    &secrets,
                )
                .is_err()
        );

        let mut reserved = fixed.clone();
        reserved.launch = StoredLaunchSpec::Remote {
            url: "https://mcp.example.com/mcp".into(),
            headers: BTreeMap::from([(
                "Mcp-Session-Id".into(),
                StoredHeader {
                    value: "{TOKEN}".into(),
                    include_if: vec!["TOKEN".into()],
                },
            )]),
        };
        assert!(
            reserved
                .validate(
                    McpInstallKind::Remote,
                    McpTransportKind::StreamableHttp,
                    &BTreeMap::new(),
                    &secrets,
                )
                .is_err()
        );
    }

    #[test]
    fn stored_docker_specs_require_the_owned_lifecycle_arguments() {
        let plugin_id = uuid::Uuid::new_v4().to_string();
        let container = format!("{DOCKER_CONTAINER_PREFIX}{plugin_id}");
        let image = format!("example/server@sha256:{}", "a".repeat(64));
        let mut arguments = [
            "run",
            "--rm",
            "-i",
            "--name",
            container.as_str(),
            "--stop-timeout",
            "2",
            "--label",
            DOCKER_OWNER_LABEL,
            "--label",
        ]
        .into_iter()
        .map(StoredArgument::literal)
        .collect::<Vec<_>>();
        arguments.push(StoredArgument::literal(format!(
            "com.developer-toolbox.mcp-plugin={plugin_id}"
        )));
        arguments.push(StoredArgument::literal(image));
        let command = "C:\\Program Files\\Docker\\docker.exe".to_owned();
        let mut spec = StoredInstallSpec {
            agent_timeouts: Default::default(),
            schema_version: 1,
            fields: Vec::new(),
            transport: McpTransportKind::Stdio,
            launch: StoredLaunchSpec::Stdio {
                command: command.clone(),
                args: arguments,
                environment: BTreeMap::new(),
                working_directory: None,
                cleanup: Some(StoredCleanupSpec::DockerContainer {
                    command,
                    name: container,
                }),
            },
            oauth_supported: false,
        };
        assert!(
            spec.validate(
                McpInstallKind::Docker,
                McpTransportKind::Stdio,
                &BTreeMap::new(),
                &BTreeMap::new(),
            )
            .is_ok()
        );
        let StoredLaunchSpec::Stdio { args, .. } = &mut spec.launch else {
            unreachable!();
        };
        args.insert(1, StoredArgument::literal("--privileged"));
        assert!(
            spec.validate(
                McpInstallKind::Docker,
                McpTransportKind::Stdio,
                &BTreeMap::new(),
                &BTreeMap::new(),
            )
            .is_err()
        );
    }
}
