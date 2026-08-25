#[cfg(any(windows, test))]
use std::ffi::OsStr;
#[cfg(any(windows, test))]
use std::path::PathBuf;

use crate::error::{AppErrorDto, AppResult};
use crate::modules::environment_variables::domain::{EnvironmentScope, EnvironmentValueKind};

#[cfg(any(windows, test))]
fn windows_executable_path(
    system_root: Option<&OsStr>,
    subdirectory: Option<&str>,
    name: &str,
) -> PathBuf {
    let Some(system_root) = system_root else {
        return PathBuf::from(name);
    };
    let mut path = PathBuf::from(system_root);
    if let Some(subdirectory) = subdirectory {
        path.push(subdirectory);
    }
    path.push(name);
    path
}

#[derive(Debug, Clone)]
pub struct PlatformEnvironmentVariable {
    pub name: String,
    pub value: String,
    pub value_kind: EnvironmentValueKind,
}

#[cfg(windows)]
mod implementation {
    use std::ffi::OsStr;
    use std::mem::size_of;
    use std::os::windows::ffi::OsStrExt;
    use std::path::Path;
    use std::process::Command;

    use windows::Win32::Foundation::{CloseHandle, HWND, LPARAM, WAIT_OBJECT_0, WPARAM};
    use windows::Win32::System::Threading::{
        GetExitCodeProcess, TerminateProcess, WaitForSingleObject,
    };
    use windows::Win32::UI::Shell::{SEE_MASK_NOCLOSEPROCESS, SHELLEXECUTEINFOW, ShellExecuteExW};
    use windows::Win32::UI::WindowsAndMessaging::{
        HWND_BROADCAST, SMTO_ABORTIFHUNG, SW_SHOWNORMAL, SendMessageTimeoutW, WM_SETTINGCHANGE,
    };
    use windows::core::PCWSTR;
    use winreg::enums::{
        HKEY_CURRENT_USER, HKEY_LOCAL_MACHINE, KEY_READ, KEY_WRITE, REG_EXPAND_SZ,
    };
    use winreg::types::FromRegValue;
    use winreg::{RegKey, RegValue};

    use super::{
        AppErrorDto, AppResult, EnvironmentScope, EnvironmentValueKind,
        PlatformEnvironmentVariable, windows_executable_path,
    };

    const USER_ENVIRONMENT_KEY: &str = "Environment";
    const SYSTEM_ENVIRONMENT_KEY: &str =
        r"SYSTEM\CurrentControlSet\Control\Session Manager\Environment";
    const ELEVATED_OPERATION_TIMEOUT_MS: u32 = 120_000;

    pub fn list(scope: EnvironmentScope) -> AppResult<Vec<PlatformEnvironmentVariable>> {
        let (root, key_path) = registry_location(scope)?;
        let key = root
            .open_subkey_with_flags(key_path, KEY_READ)
            .map_err(|error| registry_error("ENVIRONMENT_READ_FAILED", error))?;
        let mut rows = Vec::new();
        for item in key.enum_values() {
            let (name, value) =
                item.map_err(|error| registry_error("ENVIRONMENT_READ_FAILED", error))?;
            let decoded = String::from_reg_value(&value)
                .map_err(|error| registry_error("ENVIRONMENT_VALUE_INVALID", error))?;
            rows.push(PlatformEnvironmentVariable {
                name,
                value: decoded,
                value_kind: if value.vtype == REG_EXPAND_SZ {
                    EnvironmentValueKind::ExpandableString
                } else {
                    EnvironmentValueKind::String
                },
            });
        }
        Ok(rows)
    }

    pub fn save(
        scope: EnvironmentScope,
        original_name: Option<&str>,
        name: &str,
        value: &str,
        value_kind: EnvironmentValueKind,
    ) -> AppResult<()> {
        match scope {
            EnvironmentScope::WindowsUser => {
                let root = RegKey::predef(HKEY_CURRENT_USER);
                let key = root
                    .open_subkey_with_flags(USER_ENVIRONMENT_KEY, KEY_READ | KEY_WRITE)
                    .map_err(|error| registry_error("ENVIRONMENT_WRITE_FAILED", error))?;
                write_registry_value(&key, name, value, value_kind)?;
                if let Some(original_name) = original_name
                    && !original_name.eq_ignore_ascii_case(name)
                {
                    key.delete_value(original_name)
                        .map_err(|error| registry_error("ENVIRONMENT_RENAME_FAILED", error))?;
                }
            }
            EnvironmentScope::WindowsSystem => {
                let kind = match value_kind {
                    EnvironmentValueKind::String => "REG_SZ",
                    EnvironmentValueKind::ExpandableString => "REG_EXPAND_SZ",
                };
                run_elevated_reg(&[
                    "ADD",
                    &format!(r"HKLM\{SYSTEM_ENVIRONMENT_KEY}"),
                    "/v",
                    name,
                    "/t",
                    kind,
                    "/d",
                    value,
                    "/f",
                ])?;
                if let Some(original_name) = original_name
                    && !original_name.eq_ignore_ascii_case(name)
                {
                    run_elevated_reg(&[
                        "DELETE",
                        &format!(r"HKLM\{SYSTEM_ENVIRONMENT_KEY}"),
                        "/v",
                        original_name,
                        "/f",
                    ])?;
                }
            }
            EnvironmentScope::Wsl => return Err(unsupported_scope()),
        }
        broadcast_change();
        Ok(())
    }

    pub fn delete(scope: EnvironmentScope, name: &str) -> AppResult<()> {
        match scope {
            EnvironmentScope::WindowsUser => {
                let root = RegKey::predef(HKEY_CURRENT_USER);
                let key = root
                    .open_subkey_with_flags(USER_ENVIRONMENT_KEY, KEY_READ | KEY_WRITE)
                    .map_err(|error| registry_error("ENVIRONMENT_DELETE_FAILED", error))?;
                key.delete_value(name)
                    .map_err(|error| registry_error("ENVIRONMENT_DELETE_FAILED", error))?;
            }
            EnvironmentScope::WindowsSystem => run_elevated_reg(&[
                "DELETE",
                &format!(r"HKLM\{SYSTEM_ENVIRONMENT_KEY}"),
                "/v",
                name,
                "/f",
            ])?,
            EnvironmentScope::Wsl => return Err(unsupported_scope()),
        }
        broadcast_change();
        Ok(())
    }

    pub fn open_directory(path: &str) -> AppResult<()> {
        let candidate = Path::new(path);
        if !candidate.is_absolute() || !candidate.is_dir() {
            return Err(AppErrorDto::new(
                "ENVIRONMENT_DIRECTORY_INVALID",
                "该值不是当前可访问的绝对目录",
            )
            .with_field("path"));
        }
        Command::new(windows_root_executable("explorer.exe"))
            .arg(candidate)
            .spawn()
            .map_err(|error| {
                tracing::error!(%error, "failed to open environment directory");
                AppErrorDto::new(
                    "ENVIRONMENT_DIRECTORY_OPEN_FAILED",
                    "无法打开文件资源管理器",
                )
            })?;
        Ok(())
    }

    pub fn open_wsl_directory(distribution: &str, path: &str) -> AppResult<()> {
        if !path.starts_with('/') {
            return Err(
                AppErrorDto::new("ENVIRONMENT_DIRECTORY_INVALID", "该 WSL 值不是绝对目录")
                    .with_field("path"),
            );
        }
        let normalized = path.trim_start_matches('/').replace('/', r"\");
        let unc = if normalized.is_empty() {
            format!(r"\\wsl.localhost\{distribution}\")
        } else {
            format!(r"\\wsl.localhost\{distribution}\{normalized}")
        };
        Command::new(windows_root_executable("explorer.exe"))
            .arg(unc)
            .spawn()
            .map_err(|error| {
                tracing::error!(%error, "failed to open WSL environment directory");
                AppErrorDto::new("ENVIRONMENT_DIRECTORY_OPEN_FAILED", "无法打开 WSL 目录")
            })?;
        Ok(())
    }

    pub fn open_settings() -> AppResult<()> {
        Command::new(system_executable("rundll32.exe"))
            .arg("sysdm.cpl,EditEnvironmentVariables")
            .spawn()
            .map_err(|error| {
                tracing::error!(%error, "failed to open Windows environment settings");
                AppErrorDto::new(
                    "ENVIRONMENT_SETTINGS_OPEN_FAILED",
                    "无法打开 Windows 环境变量设置",
                )
            })?;
        Ok(())
    }

    fn registry_location(scope: EnvironmentScope) -> AppResult<(RegKey, &'static str)> {
        match scope {
            EnvironmentScope::WindowsUser => {
                Ok((RegKey::predef(HKEY_CURRENT_USER), USER_ENVIRONMENT_KEY))
            }
            EnvironmentScope::WindowsSystem => {
                Ok((RegKey::predef(HKEY_LOCAL_MACHINE), SYSTEM_ENVIRONMENT_KEY))
            }
            EnvironmentScope::Wsl => Err(unsupported_scope()),
        }
    }

    fn write_registry_value(
        key: &RegKey,
        name: &str,
        value: &str,
        value_kind: EnvironmentValueKind,
    ) -> AppResult<()> {
        let mut bytes = value
            .encode_utf16()
            .flat_map(u16::to_le_bytes)
            .collect::<Vec<_>>();
        bytes.extend_from_slice(&[0, 0]);
        key.set_raw_value(
            name,
            &RegValue {
                bytes,
                vtype: match value_kind {
                    EnvironmentValueKind::String => winreg::enums::REG_SZ,
                    EnvironmentValueKind::ExpandableString => REG_EXPAND_SZ,
                },
            },
        )
        .map_err(|error| registry_error("ENVIRONMENT_WRITE_FAILED", error))
    }

    fn run_elevated_reg(arguments: &[&str]) -> AppResult<()> {
        let verb = wide("runas");
        let file = wide(&system_executable("reg.exe"));
        let parameters = wide(
            &arguments
                .iter()
                .map(|argument| quote_argument(argument))
                .collect::<Vec<_>>()
                .join(" "),
        );
        let mut execute = SHELLEXECUTEINFOW {
            cbSize: size_of::<SHELLEXECUTEINFOW>() as u32,
            fMask: SEE_MASK_NOCLOSEPROCESS,
            hwnd: HWND::default(),
            lpVerb: PCWSTR(verb.as_ptr()),
            lpFile: PCWSTR(file.as_ptr()),
            lpParameters: PCWSTR(parameters.as_ptr()),
            nShow: SW_SHOWNORMAL.0,
            ..Default::default()
        };
        // SAFETY: all UTF-16 buffers remain alive for the synchronous ShellExecuteExW call and
        // the structure size/fields follow the Win32 contract.
        unsafe { ShellExecuteExW(&mut execute) }.map_err(|error| {
            tracing::warn!(%error, "elevated environment operation was declined or failed");
            AppErrorDto::new(
                "ENVIRONMENT_ELEVATION_FAILED",
                "系统环境变量修改未完成，请确认管理员授权",
            )
        })?;
        if execute.hProcess.is_invalid() {
            return Err(AppErrorDto::new(
                "ENVIRONMENT_ELEVATION_FAILED",
                "未能启动系统环境变量修改进程",
            ));
        }
        // SAFETY: hProcess was returned by ShellExecuteExW and is closed below on every branch.
        let wait = unsafe { WaitForSingleObject(execute.hProcess, ELEVATED_OPERATION_TIMEOUT_MS) };
        if wait != WAIT_OBJECT_0 {
            // SAFETY: only the short-lived reg.exe helper created above is terminated.
            let _ = unsafe { TerminateProcess(execute.hProcess, 1) };
            // SAFETY: hProcess is an owned kernel handle from ShellExecuteExW.
            let _ = unsafe { CloseHandle(execute.hProcess) };
            return Err(AppErrorDto::new(
                "ENVIRONMENT_ELEVATION_TIMEOUT",
                "系统环境变量修改等待授权超时",
            ));
        }
        let mut exit_code = 1;
        // SAFETY: the process handle remains valid until CloseHandle below.
        let exit_result = unsafe { GetExitCodeProcess(execute.hProcess, &mut exit_code) };
        // SAFETY: hProcess is an owned kernel handle and is closed exactly once.
        let _ = unsafe { CloseHandle(execute.hProcess) };
        exit_result.map_err(|error| {
            tracing::error!(%error, "failed to read elevated environment helper result");
            AppErrorDto::new("ENVIRONMENT_WRITE_FAILED", "无法确认系统环境变量修改结果")
        })?;
        if exit_code != 0 {
            return Err(AppErrorDto::new(
                "ENVIRONMENT_WRITE_FAILED",
                "系统环境变量修改失败",
            ));
        }
        Ok(())
    }

    fn quote_argument(value: &str) -> String {
        let mut quoted = String::with_capacity(value.len() + 2);
        quoted.push('"');
        let mut backslashes = 0;
        for character in value.chars() {
            if character == '\\' {
                backslashes += 1;
                continue;
            }
            if character == '"' {
                quoted.extend(std::iter::repeat_n('\\', backslashes * 2 + 1));
            } else {
                quoted.extend(std::iter::repeat_n('\\', backslashes));
            }
            backslashes = 0;
            quoted.push(character);
        }
        quoted.extend(std::iter::repeat_n('\\', backslashes * 2));
        quoted.push('"');
        quoted
    }

    fn wide(value: &str) -> Vec<u16> {
        OsStr::new(value).encode_wide().chain(Some(0)).collect()
    }

    fn system_executable(name: &str) -> String {
        let system_root = std::env::var_os("SystemRoot");
        windows_executable_path(system_root.as_deref(), Some("System32"), name)
            .to_string_lossy()
            .into_owned()
    }

    fn windows_root_executable(name: &str) -> String {
        let system_root = std::env::var_os("SystemRoot");
        windows_executable_path(system_root.as_deref(), None, name)
            .to_string_lossy()
            .into_owned()
    }

    fn broadcast_change() {
        let environment = wide("Environment");
        // SAFETY: SendMessageTimeoutW reads the null-terminated buffer only for this synchronous
        // call. HWND_BROADCAST and WM_SETTINGCHANGE are the documented notification mechanism.
        unsafe {
            SendMessageTimeoutW(
                HWND_BROADCAST,
                WM_SETTINGCHANGE,
                WPARAM(0),
                LPARAM(environment.as_ptr() as isize),
                SMTO_ABORTIFHUNG,
                2_000,
                None,
            );
        }
    }

    fn registry_error(code: &'static str, error: impl std::fmt::Display) -> AppErrorDto {
        tracing::error!(%error, error_code = code, "environment registry operation failed");
        AppErrorDto::new(code, "Windows 环境变量操作失败")
    }

    fn unsupported_scope() -> AppErrorDto {
        AppErrorDto::new("ENVIRONMENT_SCOPE_INVALID", "该操作不支持 WSL 范围")
    }
}

#[cfg(windows)]
pub use implementation::*;

#[cfg(not(windows))]
pub fn list(_scope: EnvironmentScope) -> AppResult<Vec<PlatformEnvironmentVariable>> {
    Err(AppErrorDto::new(
        "WINDOWS_REQUIRED",
        "环境变量管理仅在 Windows 应用中可用",
    ))
}

#[cfg(not(windows))]
pub fn save(
    _scope: EnvironmentScope,
    _original_name: Option<&str>,
    _name: &str,
    _value: &str,
    _value_kind: EnvironmentValueKind,
) -> AppResult<()> {
    Err(AppErrorDto::new(
        "WINDOWS_REQUIRED",
        "环境变量修改仅在 Windows 应用中可用",
    ))
}

#[cfg(not(windows))]
pub fn delete(_scope: EnvironmentScope, _name: &str) -> AppResult<()> {
    Err(AppErrorDto::new(
        "WINDOWS_REQUIRED",
        "环境变量删除仅在 Windows 应用中可用",
    ))
}

#[cfg(not(windows))]
pub fn open_directory(_path: &str) -> AppResult<()> {
    Err(AppErrorDto::new(
        "WINDOWS_REQUIRED",
        "目录跳转仅在 Windows 应用中可用",
    ))
}

#[cfg(not(windows))]
pub fn open_wsl_directory(_distribution: &str, _path: &str) -> AppResult<()> {
    Err(AppErrorDto::new(
        "WINDOWS_REQUIRED",
        "WSL 目录跳转仅在 Windows 应用中可用",
    ))
}

#[cfg(not(windows))]
pub fn open_settings() -> AppResult<()> {
    Err(AppErrorDto::new(
        "WINDOWS_REQUIRED",
        "系统设置仅在 Windows 应用中可用",
    ))
}

#[cfg(test)]
mod tests {
    use std::ffi::OsStr;
    use std::path::PathBuf;

    use super::windows_executable_path;

    #[test]
    fn resolves_explorer_from_windows_root_and_system_tools_from_system32() {
        let root = OsStr::new(r"C:\Windows");

        assert_eq!(
            windows_executable_path(Some(root), None, "explorer.exe"),
            PathBuf::from(root).join("explorer.exe"),
        );
        assert_eq!(
            windows_executable_path(Some(root), Some("System32"), "reg.exe"),
            PathBuf::from(root).join("System32").join("reg.exe"),
        );
    }

    #[test]
    fn falls_back_to_the_executable_name_without_system_root() {
        assert_eq!(
            windows_executable_path(None, None, "explorer.exe"),
            PathBuf::from("explorer.exe"),
        );
    }
}
