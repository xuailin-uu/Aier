use std::collections::HashSet;
use std::sync::Arc;
use std::time::Duration;

use base64::Engine;
use chrono::Utc;
use parking_lot::Mutex;
use tokio::process::Command;
use tokio::sync::Semaphore;

use crate::contracts::EmptyResponse;
use crate::error::{AppErrorDto, AppResult};
use crate::infrastructure::platform::windows::environment_variables as platform;

use super::domain::{
    DeleteEnvironmentVariableRequest, EnvironmentScope, EnvironmentSource, EnvironmentSourceState,
    EnvironmentValueKind, EnvironmentVariableRow, EnvironmentVariableSnapshot,
    OpenEnvironmentDirectoryRequest, SaveEnvironmentVariableRequest,
};

const MAX_ROWS: usize = 4_096;
const MAX_DISTRIBUTIONS: usize = 16;
const MAX_NAME_CHARS: usize = 255;
const MAX_VALUE_CHARS: usize = 65_535;
const MAX_PATH_ENTRIES: usize = 512;
const MAX_WSL_OUTPUT_BYTES: usize = 4 * 1024 * 1024;
const EXTERNAL_TIMEOUT: Duration = Duration::from_secs(15);

const WSL_ENVIRONMENT_SCRIPT: &str = r##"
set -eu
action=$1
name=$2
payload=${3-}
directory="$HOME/.config/tools-desktop"
environment_file="$directory/environment"
profile_file="$HOME/.profile"
mkdir -p "$directory"
touch "$environment_file" "$profile_file"
source_line='. "$HOME/.config/tools-desktop/environment"'
if ! grep -Fqx "$source_line" "$profile_file"; then
  printf '\n# tools-desktop environment\n%s\n' "$source_line" >> "$profile_file"
fi
temporary_file=$(mktemp "$directory/environment.XXXXXX")
marker="# tools-desktop:$name "
awk -v prefix="$marker" 'index($0, prefix) != 1 { print }' "$environment_file" > "$temporary_file"
if [ "$action" = set ]; then
  printf '%s%s\n' "$marker" "export $name=\"\$(printf '%s' '$payload' | base64 -d)\"" >> "$temporary_file"
else
  printf '%s%s\n' "$marker" "unset $name" >> "$temporary_file"
fi
chmod 600 "$temporary_file"
mv "$temporary_file" "$environment_file"
"##;

#[derive(Debug, Clone)]
struct StoredValue {
    value: String,
    value_kind: EnvironmentValueKind,
}

#[derive(Debug, Clone)]
struct EnvironmentMutationBackup {
    scope: EnvironmentScope,
    distribution: Option<String>,
    before_name: String,
    before_value: Option<StoredValue>,
    after_name: String,
}

impl EnvironmentMutationBackup {
    fn label(&self) -> String {
        if self.before_value.is_none() {
            format!("撤销新建 {}", self.after_name)
        } else {
            format!("恢复 {}", self.before_name)
        }
    }
}

#[derive(Clone)]
pub struct EnvironmentVariableService {
    blocking_slots: Arc<Semaphore>,
    mutation_lock: Arc<tokio::sync::Mutex<()>>,
    last_backup: Arc<Mutex<Option<EnvironmentMutationBackup>>>,
}

impl EnvironmentVariableService {
    pub fn new(blocking_slots: Arc<Semaphore>) -> Self {
        Self {
            blocking_slots,
            mutation_lock: Arc::new(tokio::sync::Mutex::new(())),
            last_backup: Arc::new(Mutex::new(None)),
        }
    }

    pub async fn list(&self) -> AppResult<EnvironmentVariableSnapshot> {
        let mut sources = Vec::new();
        let mut rows = Vec::new();
        let mut truncated = false;

        for (scope, label) in [
            (EnvironmentScope::WindowsUser, "Windows 用户"),
            (EnvironmentScope::WindowsSystem, "Windows 系统"),
        ] {
            match self.list_windows(scope).await {
                Ok(values) => {
                    sources.push(available_source(scope, label, None));
                    append_rows(&mut rows, values, scope, label, None, &mut truncated);
                }
                Err(error) => sources.push(unavailable_source(scope, label, None, error.message)),
            }
        }

        match self.list_wsl_distributions().await {
            Ok(distributions) if distributions.is_empty() => sources.push(unavailable_source(
                EnvironmentScope::Wsl,
                "WSL",
                None,
                "未发现可用的 WSL 发行版".to_string(),
            )),
            Ok(distributions) => {
                for distribution in distributions.into_iter().take(MAX_DISTRIBUTIONS) {
                    match self.list_wsl(&distribution).await {
                        Ok(values) => {
                            sources.push(available_source(
                                EnvironmentScope::Wsl,
                                &format!("WSL · {distribution}"),
                                Some(distribution.clone()),
                            ));
                            append_rows(
                                &mut rows,
                                values,
                                EnvironmentScope::Wsl,
                                &format!("WSL · {distribution}"),
                                Some(distribution),
                                &mut truncated,
                            );
                        }
                        Err(error) => sources.push(unavailable_source(
                            EnvironmentScope::Wsl,
                            &format!("WSL · {distribution}"),
                            Some(distribution),
                            error.message,
                        )),
                    }
                }
            }
            Err(error) => sources.push(unavailable_source(
                EnvironmentScope::Wsl,
                "WSL",
                None,
                error.message,
            )),
        }

        rows.sort_by(|left, right| {
            scope_order(left.scope)
                .cmp(&scope_order(right.scope))
                .then_with(|| left.distribution.cmp(&right.distribution))
                .then_with(|| left.name.to_lowercase().cmp(&right.name.to_lowercase()))
        });
        let backup = self.last_backup.lock().clone();
        Ok(EnvironmentVariableSnapshot {
            captured_at: Utc::now().to_rfc3339(),
            truncated,
            restore_available: backup.is_some(),
            restore_label: backup.as_ref().map(EnvironmentMutationBackup::label),
            sources,
            rows,
        })
    }

    pub async fn save(
        &self,
        request: SaveEnvironmentVariableRequest,
    ) -> AppResult<EnvironmentVariableSnapshot> {
        let _guard = self.mutation_lock.lock().await;
        validate_name(request.scope, &request.name)?;
        validate_distribution(request.scope, request.distribution.as_deref())?;
        let original_name = request.original_name.as_deref().unwrap_or(&request.name);
        validate_name(request.scope, original_name)?;
        let value = normalized_value(
            request.scope,
            &request.name,
            &request.value,
            request.path_entries.as_deref(),
        )?;
        let current_rows = self
            .rows_for_scope(request.scope, request.distribution.as_deref())
            .await?;
        let existing = find_variable(&current_rows, original_name);
        validate_expected(existing, request.expected_value.as_deref())?;
        if !original_name.eq_ignore_ascii_case(&request.name)
            && find_variable(&current_rows, &request.name).is_some()
        {
            return Err(
                AppErrorDto::new("ENVIRONMENT_NAME_EXISTS", "目标变量名已存在").with_field("name"),
            );
        }

        self.write_value(
            request.scope,
            request.distribution.as_deref(),
            Some(original_name),
            &request.name,
            &value,
            request.value_kind,
        )
        .await?;
        *self.last_backup.lock() = Some(EnvironmentMutationBackup {
            scope: request.scope,
            distribution: request.distribution,
            before_name: original_name.to_string(),
            before_value: existing.map(|row| StoredValue {
                value: row.value.clone(),
                value_kind: row.value_kind,
            }),
            after_name: request.name,
        });
        self.list().await
    }

    pub async fn delete(
        &self,
        request: DeleteEnvironmentVariableRequest,
    ) -> AppResult<EnvironmentVariableSnapshot> {
        let _guard = self.mutation_lock.lock().await;
        validate_name(request.scope, &request.name)?;
        validate_distribution(request.scope, request.distribution.as_deref())?;
        let current_rows = self
            .rows_for_scope(request.scope, request.distribution.as_deref())
            .await?;
        let existing = find_variable(&current_rows, &request.name)
            .ok_or_else(|| AppErrorDto::new("ENVIRONMENT_NOT_FOUND", "环境变量已不存在"))?;
        validate_expected(Some(existing), Some(&request.expected_value))?;
        self.delete_value(
            request.scope,
            request.distribution.as_deref(),
            &request.name,
        )
        .await?;
        *self.last_backup.lock() = Some(EnvironmentMutationBackup {
            scope: request.scope,
            distribution: request.distribution,
            before_name: request.name.clone(),
            before_value: Some(StoredValue {
                value: existing.value.clone(),
                value_kind: existing.value_kind,
            }),
            after_name: request.name,
        });
        self.list().await
    }

    pub async fn restore_last_change(&self) -> AppResult<EnvironmentVariableSnapshot> {
        let _guard = self.mutation_lock.lock().await;
        let backup = self.last_backup.lock().clone().ok_or_else(|| {
            AppErrorDto::new(
                "ENVIRONMENT_RESTORE_UNAVAILABLE",
                "没有可恢复的环境变量修改",
            )
        })?;
        match backup.before_value.as_ref() {
            Some(value) => {
                self.write_value(
                    backup.scope,
                    backup.distribution.as_deref(),
                    Some(&backup.after_name),
                    &backup.before_name,
                    &value.value,
                    value.value_kind,
                )
                .await?;
            }
            None => {
                self.delete_value(
                    backup.scope,
                    backup.distribution.as_deref(),
                    &backup.after_name,
                )
                .await?;
            }
        }
        *self.last_backup.lock() = None;
        self.list().await
    }

    pub async fn open_directory(
        &self,
        request: OpenEnvironmentDirectoryRequest,
    ) -> AppResult<EmptyResponse> {
        validate_name(request.scope, &request.variable_name)?;
        validate_distribution(request.scope, request.distribution.as_deref())?;
        match request.scope {
            EnvironmentScope::Wsl => {
                let distribution = request.distribution.clone().ok_or_else(|| {
                    AppErrorDto::new("ENVIRONMENT_DISTRIBUTION_REQUIRED", "请选择 WSL 发行版")
                })?;
                self.run_wsl(
                    &distribution,
                    &["--exec", "test", "-d", "--", &request.path],
                    4_096,
                )
                .await?;
                self.run_blocking(move || {
                    platform::open_wsl_directory(&distribution, &request.path)
                })
                .await?;
            }
            _ => {
                self.run_blocking(move || platform::open_directory(&request.path))
                    .await?;
            }
        }
        Ok(EmptyResponse { ok: true })
    }

    pub async fn open_settings(&self) -> AppResult<EmptyResponse> {
        self.run_blocking(platform::open_settings).await?;
        Ok(EmptyResponse { ok: true })
    }

    async fn rows_for_scope(
        &self,
        scope: EnvironmentScope,
        distribution: Option<&str>,
    ) -> AppResult<Vec<platform::PlatformEnvironmentVariable>> {
        match scope {
            EnvironmentScope::Wsl => self.list_wsl(distribution.unwrap_or_default()).await,
            _ => self.list_windows(scope).await,
        }
    }

    async fn list_windows(
        &self,
        scope: EnvironmentScope,
    ) -> AppResult<Vec<platform::PlatformEnvironmentVariable>> {
        self.run_blocking(move || platform::list(scope)).await
    }

    async fn list_wsl_distributions(&self) -> AppResult<Vec<String>> {
        let output = self
            .run_external("wsl.exe", &["--list", "--quiet"], 64 * 1024)
            .await?;
        let decoded = decode_windows_output(&output);
        let mut seen = HashSet::new();
        Ok(decoded
            .lines()
            .map(str::trim)
            .filter(|value| !value.is_empty())
            .filter(|value| seen.insert((*value).to_string()))
            .take(MAX_DISTRIBUTIONS)
            .map(str::to_string)
            .collect())
    }

    async fn list_wsl(
        &self,
        distribution: &str,
    ) -> AppResult<Vec<platform::PlatformEnvironmentVariable>> {
        validate_distribution(EnvironmentScope::Wsl, Some(distribution))?;
        let output = self
            .run_wsl(
                distribution,
                &["--exec", "/bin/sh", "-lc", "env -0"],
                MAX_WSL_OUTPUT_BYTES,
            )
            .await?;
        parse_wsl_environment(&output)
    }

    async fn write_value(
        &self,
        scope: EnvironmentScope,
        distribution: Option<&str>,
        original_name: Option<&str>,
        name: &str,
        value: &str,
        value_kind: EnvironmentValueKind,
    ) -> AppResult<()> {
        if scope == EnvironmentScope::Wsl {
            let distribution = distribution.ok_or_else(|| {
                AppErrorDto::new("ENVIRONMENT_DISTRIBUTION_REQUIRED", "请选择 WSL 发行版")
            })?;
            if let Some(original_name) = original_name
                && original_name != name
            {
                self.mutate_wsl(distribution, "delete", original_name, "")
                    .await?;
            }
            self.mutate_wsl(distribution, "set", name, value).await
        } else {
            let original_name = original_name.map(str::to_string);
            let name = name.to_string();
            let value = value.to_string();
            self.run_blocking(move || {
                platform::save(scope, original_name.as_deref(), &name, &value, value_kind)
            })
            .await
        }
    }

    async fn delete_value(
        &self,
        scope: EnvironmentScope,
        distribution: Option<&str>,
        name: &str,
    ) -> AppResult<()> {
        if scope == EnvironmentScope::Wsl {
            self.mutate_wsl(distribution.unwrap_or_default(), "delete", name, "")
                .await
        } else {
            let name = name.to_string();
            self.run_blocking(move || platform::delete(scope, &name))
                .await
        }
    }

    async fn mutate_wsl(
        &self,
        distribution: &str,
        action: &str,
        name: &str,
        value: &str,
    ) -> AppResult<()> {
        validate_distribution(EnvironmentScope::Wsl, Some(distribution))?;
        validate_name(EnvironmentScope::Wsl, name)?;
        let payload = base64::engine::general_purpose::STANDARD.encode(value.as_bytes());
        self.run_wsl(
            distribution,
            &[
                "--exec",
                "/bin/sh",
                "-c",
                WSL_ENVIRONMENT_SCRIPT,
                "tools-desktop-env",
                action,
                name,
                &payload,
            ],
            32 * 1024,
        )
        .await?;
        Ok(())
    }

    async fn run_wsl(
        &self,
        distribution: &str,
        arguments: &[&str],
        max_output_bytes: usize,
    ) -> AppResult<Vec<u8>> {
        let mut full_arguments = vec!["--distribution", distribution];
        full_arguments.extend_from_slice(arguments);
        self.run_external("wsl.exe", &full_arguments, max_output_bytes)
            .await
    }

    async fn run_external(
        &self,
        executable: &str,
        arguments: &[&str],
        max_output_bytes: usize,
    ) -> AppResult<Vec<u8>> {
        let _permit = self
            .blocking_slots
            .clone()
            .acquire_owned()
            .await
            .map_err(|_| {
                AppErrorDto::new("APP_SHUTTING_DOWN", "应用正在退出，无法继续环境变量操作")
            })?;
        let mut command = Command::new(executable);
        command.args(arguments).kill_on_drop(true);
        let output = tokio::time::timeout(EXTERNAL_TIMEOUT, command.output())
            .await
            .map_err(|_| {
                AppErrorDto::new("ENVIRONMENT_COMMAND_TIMEOUT", "环境变量外部命令执行超时")
            })?
            .map_err(|error| {
                tracing::warn!(%error, executable, "environment external command failed to start");
                AppErrorDto::new(
                    "ENVIRONMENT_COMMAND_UNAVAILABLE",
                    "无法启动环境变量所需的系统命令",
                )
            })?;
        if !output.status.success() {
            return Err(AppErrorDto::new(
                "ENVIRONMENT_COMMAND_FAILED",
                "环境变量系统命令执行失败",
            ));
        }
        if output.stdout.len() > max_output_bytes {
            return Err(AppErrorDto::new(
                "ENVIRONMENT_OUTPUT_TOO_LARGE",
                "环境变量数据超出读取上限",
            ));
        }
        Ok(output.stdout)
    }

    async fn run_blocking<T, F>(&self, operation: F) -> AppResult<T>
    where
        T: Send + 'static,
        F: FnOnce() -> AppResult<T> + Send + 'static,
    {
        let permit = self
            .blocking_slots
            .clone()
            .acquire_owned()
            .await
            .map_err(|_| {
                AppErrorDto::new("APP_SHUTTING_DOWN", "应用正在退出，无法继续环境变量操作")
            })?;
        tokio::task::spawn_blocking(move || {
            let _permit = permit;
            operation()
        })
        .await
        .map_err(|error| {
            tracing::error!(%error, "environment blocking worker failed");
            AppErrorDto::new("ENVIRONMENT_WORKER_FAILED", "环境变量后台任务执行失败")
        })?
    }
}

fn append_rows(
    rows: &mut Vec<EnvironmentVariableRow>,
    values: Vec<platform::PlatformEnvironmentVariable>,
    scope: EnvironmentScope,
    source_label: &str,
    distribution: Option<String>,
    truncated: &mut bool,
) {
    for value in values {
        if rows.len() >= MAX_ROWS {
            *truncated = true;
            break;
        }
        rows.push(EnvironmentVariableRow {
            row_id: format!(
                "{}:{}:{}",
                scope_key(scope),
                distribution.as_deref().unwrap_or("windows"),
                value.name.to_lowercase()
            ),
            scope,
            source_label: source_label.to_string(),
            distribution: distribution.clone(),
            is_path: is_path_name(&value.name),
            name: value.name,
            value: value.value,
            value_kind: value.value_kind,
            redacted: false,
            editable: true,
        });
    }
}

fn parse_wsl_environment(output: &[u8]) -> AppResult<Vec<platform::PlatformEnvironmentVariable>> {
    let mut rows = Vec::new();
    for entry in output
        .split(|byte| *byte == 0)
        .filter(|entry| !entry.is_empty())
    {
        let value = std::str::from_utf8(entry).map_err(|_| {
            AppErrorDto::new(
                "ENVIRONMENT_WSL_ENCODING_INVALID",
                "WSL 环境变量不是有效 UTF-8",
            )
        })?;
        let Some((name, value)) = value.split_once('=') else {
            continue;
        };
        if name.is_empty() || name.chars().count() > MAX_NAME_CHARS {
            continue;
        }
        rows.push(platform::PlatformEnvironmentVariable {
            name: name.to_string(),
            value: value.chars().take(MAX_VALUE_CHARS).collect(),
            value_kind: EnvironmentValueKind::String,
        });
        if rows.len() >= MAX_ROWS {
            break;
        }
    }
    Ok(rows)
}

fn normalized_value(
    scope: EnvironmentScope,
    _name: &str,
    value: &str,
    path_entries: Option<&[String]>,
) -> AppResult<String> {
    if value.chars().count() > MAX_VALUE_CHARS {
        return Err(
            AppErrorDto::new("ENVIRONMENT_VALUE_TOO_LONG", "环境变量值过长").with_field("value"),
        );
    }
    if path_entries.is_none() {
        return Ok(value.to_string());
    }
    let entries = path_entries.unwrap_or_default();
    if entries.len() > MAX_PATH_ENTRIES {
        return Err(
            AppErrorDto::new("ENVIRONMENT_PATH_TOO_LARGE", "Path 条目数量超出上限")
                .with_field("pathEntries"),
        );
    }
    if entries.iter().any(|entry| entry.contains('\0')) {
        return Err(
            AppErrorDto::new("ENVIRONMENT_PATH_INVALID", "Path 条目包含非法字符")
                .with_field("pathEntries"),
        );
    }
    Ok(entries.join(match scope {
        EnvironmentScope::Wsl => ":",
        _ => ";",
    }))
}

fn validate_name(scope: EnvironmentScope, name: &str) -> AppResult<()> {
    if name.is_empty() || name.chars().count() > MAX_NAME_CHARS || name.contains(['=', '\0']) {
        return Err(
            AppErrorDto::new("ENVIRONMENT_NAME_INVALID", "环境变量名无效").with_field("name"),
        );
    }
    if scope == EnvironmentScope::Wsl {
        let mut chars = name.chars();
        let valid_first = chars
            .next()
            .is_some_and(|value| value == '_' || value.is_ascii_alphabetic());
        if !valid_first || !chars.all(|value| value == '_' || value.is_ascii_alphanumeric()) {
            return Err(AppErrorDto::new(
                "ENVIRONMENT_NAME_INVALID",
                "WSL 变量名只能包含字母、数字和下划线，且不能以数字开头",
            )
            .with_field("name"));
        }
    }
    Ok(())
}

fn validate_distribution(scope: EnvironmentScope, distribution: Option<&str>) -> AppResult<()> {
    if scope != EnvironmentScope::Wsl {
        if distribution.is_some() {
            return Err(AppErrorDto::new(
                "ENVIRONMENT_DISTRIBUTION_INVALID",
                "Windows 变量不能指定 WSL 发行版",
            ));
        }
        return Ok(());
    }
    let value = distribution
        .filter(|value| !value.is_empty())
        .ok_or_else(|| {
            AppErrorDto::new("ENVIRONMENT_DISTRIBUTION_REQUIRED", "请选择 WSL 发行版")
        })?;
    if value.chars().count() > 128
        || !value
            .chars()
            .all(|character| character.is_ascii_alphanumeric() || " ._-".contains(character))
    {
        return Err(AppErrorDto::new(
            "ENVIRONMENT_DISTRIBUTION_INVALID",
            "WSL 发行版名称无效",
        ));
    }
    Ok(())
}

fn validate_expected(
    existing: Option<&platform::PlatformEnvironmentVariable>,
    expected: Option<&str>,
) -> AppResult<()> {
    match (existing, expected) {
        (None, None) => Ok(()),
        (Some(value), Some(expected)) if value.value == expected => Ok(()),
        (None, Some(_)) => Err(AppErrorDto::new(
            "ENVIRONMENT_NOT_FOUND",
            "环境变量已不存在",
        )),
        (Some(_), None) => {
            Err(AppErrorDto::new("ENVIRONMENT_NAME_EXISTS", "环境变量名已存在").with_field("name"))
        }
        (Some(_), Some(_)) => Err(AppErrorDto::new(
            "ENVIRONMENT_CHANGED",
            "环境变量已被其他程序修改，请刷新后重试",
        )),
    }
}

fn find_variable<'a>(
    rows: &'a [platform::PlatformEnvironmentVariable],
    name: &str,
) -> Option<&'a platform::PlatformEnvironmentVariable> {
    rows.iter().find(|row| row.name.eq_ignore_ascii_case(name))
}

fn available_source(
    scope: EnvironmentScope,
    label: &str,
    distribution: Option<String>,
) -> EnvironmentSource {
    EnvironmentSource {
        scope,
        label: label.to_string(),
        distribution,
        state: EnvironmentSourceState::Available,
        message: None,
        editable: true,
    }
}

fn unavailable_source(
    scope: EnvironmentScope,
    label: &str,
    distribution: Option<String>,
    message: String,
) -> EnvironmentSource {
    EnvironmentSource {
        scope,
        label: label.to_string(),
        distribution,
        state: EnvironmentSourceState::Unavailable,
        message: Some(message),
        editable: false,
    }
}

fn decode_windows_output(output: &[u8]) -> String {
    if output.len() >= 2 && output.iter().skip(1).step_by(2).any(|byte| *byte == 0) {
        let words = output
            .chunks_exact(2)
            .map(|chunk| u16::from_le_bytes([chunk[0], chunk[1]]))
            .collect::<Vec<_>>();
        String::from_utf16_lossy(&words)
    } else {
        String::from_utf8_lossy(output).into_owned()
    }
}

fn is_path_name(name: &str) -> bool {
    name.eq_ignore_ascii_case("path")
}

fn scope_key(scope: EnvironmentScope) -> &'static str {
    match scope {
        EnvironmentScope::WindowsUser => "windows-user",
        EnvironmentScope::WindowsSystem => "windows-system",
        EnvironmentScope::Wsl => "wsl",
    }
}

fn scope_order(scope: EnvironmentScope) -> u8 {
    match scope {
        EnvironmentScope::WindowsUser => 0,
        EnvironmentScope::WindowsSystem => 1,
        EnvironmentScope::Wsl => 2,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_nul_separated_wsl_environment() {
        let rows = parse_wsl_environment(b"HOME=/home/dev\0PATH=/usr/bin:/bin\0EMPTY=\0")
            .expect("environment should parse");

        assert_eq!(rows.len(), 3);
        assert_eq!(rows[1].name, "PATH");
        assert_eq!(rows[1].value, "/usr/bin:/bin");
    }

    #[test]
    fn path_request_uses_scope_separator_and_preserves_order() {
        let entries = vec!["C:\\Tools".to_string(), "D:\\SDK".to_string()];
        assert_eq!(
            normalized_value(EnvironmentScope::WindowsUser, "Path", "", Some(&entries))
                .expect("Windows Path should join"),
            r"C:\Tools;D:\SDK"
        );
        let wsl = vec!["/usr/local/bin".to_string(), "/usr/bin".to_string()];
        assert_eq!(
            normalized_value(EnvironmentScope::Wsl, "PATH", "", Some(&wsl))
                .expect("WSL Path should join"),
            "/usr/local/bin:/usr/bin"
        );
    }

    #[test]
    fn wsl_names_are_strict_but_windows_names_allow_spaces() {
        assert!(validate_name(EnvironmentScope::WindowsUser, "SDK Home").is_ok());
        assert!(validate_name(EnvironmentScope::Wsl, "SDK_HOME").is_ok());
        assert!(validate_name(EnvironmentScope::Wsl, "SDK HOME").is_err());
        assert!(validate_name(EnvironmentScope::Wsl, "9SDK").is_err());
    }
}
