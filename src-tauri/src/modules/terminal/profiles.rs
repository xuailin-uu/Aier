use std::ffi::OsString;
use std::path::{Path, PathBuf};

use base64::Engine;
use portable_pty::CommandBuilder;

use crate::contracts::{ShellCapabilities, ShellKind, ShellProfile};
use crate::error::{AppErrorDto, AppResult};
use crate::modules::windows_path::{is_unc_path, normalize_wsl_unc_path};

const TERMINAL_PROGRAM: &str = "tools-desktop";
const TERMINAL_PROGRAM_VERSION: &str = env!("CARGO_PKG_VERSION");
const TERMINAL_TYPE: &str = "xterm-256color";
const COLOR_TERMINAL: &str = "truecolor";

pub struct ResolvedShell {
    pub command: CommandBuilder,
    pub capabilities: ShellCapabilities,
    pub initial_cwd: Option<PathBuf>,
    pub nonce: String,
}

pub fn list_profiles() -> Vec<ShellProfile> {
    vec![
        profile(
            ShellKind::PowerShell7,
            "PowerShell 7",
            executable_for(ShellKind::PowerShell7).is_some(),
        ),
        profile(
            ShellKind::WindowsPowerShell,
            "Windows PowerShell",
            executable_for(ShellKind::WindowsPowerShell).is_some(),
        ),
        profile(
            ShellKind::Cmd,
            "命令提示符",
            executable_for(ShellKind::Cmd).is_some(),
        ),
        profile(
            ShellKind::Bash,
            "Bash（Git Bash）",
            executable_for(ShellKind::Bash).is_some(),
        ),
        profile(
            ShellKind::WslDefault,
            "WSL（默认发行版）",
            executable_for(ShellKind::WslDefault).is_some(),
        ),
    ]
}

pub fn capabilities(kind: ShellKind) -> ShellCapabilities {
    match kind {
        ShellKind::PowerShell7 | ShellKind::WindowsPowerShell => ShellCapabilities {
            command_blocks: true,
            cwd_tracking: true,
            exit_code: true,
            bracketed_paste: true,
        },
        ShellKind::Cmd => ShellCapabilities {
            command_blocks: true,
            cwd_tracking: true,
            exit_code: false,
            bracketed_paste: false,
        },
        ShellKind::Bash => ShellCapabilities {
            command_blocks: false,
            cwd_tracking: false,
            exit_code: false,
            bracketed_paste: false,
        },
        ShellKind::WslDefault => ShellCapabilities {
            command_blocks: false,
            cwd_tracking: true,
            exit_code: false,
            bracketed_paste: false,
        },
    }
}

pub fn resolve_shell(kind: ShellKind, requested_cwd: Option<&str>) -> AppResult<ResolvedShell> {
    let executable = executable_for(kind)
        .ok_or_else(|| AppErrorDto::new("terminal.profile_unavailable", "所选 Shell 当前不可用"))?;
    let nonce = uuid::Uuid::new_v4().simple().to_string();
    let initial_cwd = resolve_initial_cwd(kind, requested_cwd, &executable)?;
    let mut command = CommandBuilder::new(executable);
    configure_terminal_environment(&mut command);

    match kind {
        ShellKind::PowerShell7 | ShellKind::WindowsPowerShell => {
            let script = powershell_integration_script(&nonce);
            let encoded = base64::engine::general_purpose::STANDARD.encode(script.as_bytes());
            command.env("TOOLS_DESKTOP_INTEGRATION", encoded);
            command.args([
                "-NoLogo",
                "-NoExit",
                "-Command",
                "try { $__td=[Text.Encoding]::UTF8.GetString([Convert]::FromBase64String($env:TOOLS_DESKTOP_INTEGRATION)); Invoke-Expression $__td } finally { Remove-Item Env:TOOLS_DESKTOP_INTEGRATION -ErrorAction SilentlyContinue; Remove-Variable __td -ErrorAction SilentlyContinue }",
            ]);
            if let Some(cwd) = &initial_cwd {
                command.cwd(cwd);
            }
        }
        ShellKind::Cmd => {
            let prompt =
                format!("$E]633;D;{nonce}$E\\$E]633;A;{nonce};$P$E\\$P$G$E]633;B;{nonce}$E\\");
            command.env("PROMPT", prompt);
            command.args(["/D"]);
            if let Some(cwd) = &initial_cwd {
                command.cwd(cwd);
            }
        }
        ShellKind::Bash => {
            command.args(["--login", "-i"]);
            if let Some(cwd) = &initial_cwd {
                command.cwd(cwd);
            }
        }
        ShellKind::WslDefault => {
            let requested = requested_cwd
                .map(path_for_wsl_argument)
                .transpose()?
                .unwrap_or_else(|| "~".to_string());
            let integration = wsl_bash_integration_script(&nonce);
            let bootstrap = format!(
                r#"__td_rc="${{TMPDIR:-/tmp}}/.tools-desktop-{nonce}-$$.bash"; trap 'rm -f -- "$__td_rc"' EXIT; umask 077; printf '%s' "$1" > "$__td_rc" || exit 1; exec /bin/bash --rcfile "$__td_rc" -i"#,
            );
            command.args([
                "--cd",
                &requested,
                "--exec",
                "/bin/bash",
                "--noprofile",
                "--norc",
                "-c",
                &bootstrap,
                "tools-desktop",
                &integration,
            ]);
        }
    }

    Ok(ResolvedShell {
        command,
        capabilities: capabilities(kind),
        initial_cwd,
        nonce,
    })
}

fn configure_terminal_environment(command: &mut CommandBuilder) {
    // VS Code gives terminal applications an explicit host identity. Without
    // one, a desktop app started from Windows Terminal can leak WT_SESSION to
    // its child PTYs. Codex then selects its Windows Terminal-only full-screen
    // scrollback strategy even though the real renderer is xterm.js, causing
    // cursor-addressed output to replace history instead of growing it.
    command.env("TERM_PROGRAM", TERMINAL_PROGRAM);
    command.env("TERM_PROGRAM_VERSION", TERMINAL_PROGRAM_VERSION);
    command.env("TERM", TERMINAL_TYPE);
    command.env("COLORTERM", COLOR_TERMINAL);
    command.env_remove("WT_SESSION");
    command.env_remove("WT_PROFILE_ID");
}

fn profile(kind: ShellKind, display_name: &str, available: bool) -> ShellProfile {
    ShellProfile {
        id: kind.as_storage_key().to_string(),
        kind,
        display_name: display_name.to_string(),
        available,
        capabilities: capabilities(kind),
    }
}

#[cfg(windows)]
pub(crate) fn executable_for(kind: ShellKind) -> Option<OsString> {
    let system_root =
        std::env::var_os("SystemRoot").unwrap_or_else(|| OsString::from(r"C:\Windows"));
    let fixed = |segments: &[&str]| {
        let mut path = PathBuf::from(&system_root);
        for segment in segments {
            path.push(segment);
        }
        path.exists().then(|| path.into_os_string())
    };
    match kind {
        ShellKind::PowerShell7 => find_on_path("pwsh.exe"),
        ShellKind::Bash => ["ProgramFiles", "ProgramFiles(x86)"]
            .into_iter()
            .filter_map(std::env::var_os)
            .map(PathBuf::from)
            .map(|path| path.join("Git/bin/bash.exe"))
            .find(|path| path.is_file())
            .map(PathBuf::into_os_string)
            .or_else(|| {
                find_on_path("bash.exe")
                    .filter(|path| !Path::new(path).starts_with(Path::new(&system_root)))
            }),
        ShellKind::WindowsPowerShell => {
            fixed(&["System32", "WindowsPowerShell", "v1.0", "powershell.exe"])
        }
        ShellKind::Cmd => fixed(&["System32", "cmd.exe"]),
        ShellKind::WslDefault => fixed(&["System32", "wsl.exe"]),
    }
}

#[cfg(not(windows))]
pub(crate) fn executable_for(_kind: ShellKind) -> Option<OsString> {
    None
}

#[cfg(windows)]
fn find_on_path(name: &str) -> Option<OsString> {
    std::env::var_os("PATH")
        .into_iter()
        .flat_map(|path| std::env::split_paths(&path).collect::<Vec<_>>())
        .map(|directory| directory.join(name))
        .find(|candidate| candidate.is_file())
        .map(PathBuf::into_os_string)
}

fn resolve_initial_cwd(
    kind: ShellKind,
    requested: Option<&str>,
    executable: &std::ffi::OsStr,
) -> AppResult<Option<PathBuf>> {
    if kind == ShellKind::WslDefault {
        return resolve_wsl_initial_cwd(executable, requested);
    }
    let home = std::env::var_os("USERPROFILE").map(PathBuf::from);
    if let Some(requested) = requested {
        return validate_terminal_directory(Path::new(requested)).map(Some);
    }
    let candidate = home;
    let Some(candidate) = candidate else {
        return Ok(None);
    };
    validate_terminal_directory(&candidate).map(Some)
}

#[cfg(windows)]
fn resolve_wsl_initial_cwd(
    _executable: &std::ffi::OsStr,
    requested: Option<&str>,
) -> AppResult<Option<PathBuf>> {
    if let Some(requested) = requested
        && let Ok(directory) = validate_terminal_directory(Path::new(requested))
    {
        return Ok(Some(directory));
    }
    // The interactive Bash integration reports its first physical directory from
    // the existing PTY. Avoid spawning a second `wsl.exe` solely to discover $HOME.
    Ok(None)
}

#[cfg(not(windows))]
fn resolve_wsl_initial_cwd(
    _executable: &std::ffi::OsStr,
    _requested: Option<&str>,
) -> AppResult<Option<PathBuf>> {
    Ok(None)
}

pub(crate) fn path_for_wsl_argument(path: &str) -> AppResult<String> {
    let normalized = normalize_wsl_unc_path(Path::new(path))
        .map(|path| path.to_string_lossy().replace('\\', "/"))
        .unwrap_or_else(|| path.replace('\\', "/"));
    let lower = normalized.to_ascii_lowercase();
    if lower.starts_with("//wsl.localhost/") || lower.starts_with("//wsl$/") {
        let mut parts = normalized.split('/').filter(|part| !part.is_empty());
        let _host = parts.next();
        let _distribution = parts.next();
        return Ok(format!("/{}", parts.collect::<Vec<_>>().join("/")));
    }
    let bytes = normalized.as_bytes();
    if bytes.len() >= 3 && bytes[1] == b':' && bytes[2] == b'/' && bytes[0].is_ascii_alphabetic() {
        let drive = (bytes[0] as char).to_ascii_lowercase();
        return Ok(format!("/mnt/{drive}/{}", &normalized[3..]));
    }
    if normalized.starts_with('/') || normalized == "~" {
        return Ok(normalized);
    }
    Err(AppErrorDto::new(
        "file.path_conversion_failed",
        "无法将启动目录转换为 WSL 路径",
    ))
}

pub fn validate_terminal_directory(path: &Path) -> AppResult<PathBuf> {
    let candidate = normalize_wsl_unc_path(path).unwrap_or_else(|| path.to_path_buf());
    let raw = candidate.to_string_lossy();
    let lower = raw.to_ascii_lowercase();
    if raw.contains('\0') || lower.starts_with(r"\\.\") || lower.starts_with(r"\\?\globalroot") {
        return Err(AppErrorDto::new("file.path_invalid", "终端工作目录无效"));
    }
    if is_unc_path(&candidate) && normalize_wsl_unc_path(&candidate).is_none() {
        return Err(AppErrorDto::new(
            "file.remote_unc_denied",
            "首版不支持远程 UNC 工作目录",
        ));
    }
    let canonical = dunce::canonicalize(&candidate)
        .map_err(|_| AppErrorDto::new("file.directory_not_found", "终端工作目录不存在"))?;
    let canonical = normalize_wsl_unc_path(&canonical).unwrap_or(canonical);
    if !canonical.is_dir() {
        return Err(AppErrorDto::new(
            "file.not_directory",
            "终端工作目录不是目录",
        ));
    }
    Ok(canonical)
}

fn powershell_integration_script(nonce: &str) -> String {
    format!(
        r#"
$Global:__ToolsDesktopNonce = '{nonce}'
$Global:__ToolsDesktopLastHistoryId = -1
$Global:__ToolsDesktopFirstPrompt = $true
$Global:__ToolsDesktopEsc = [char]27
$Global:__ToolsDesktopBel = [char]7
$Global:__ToolsDesktopOriginalPrompt = $function:prompt
function Global:prompt {{
  $lastSucceeded = $?
  $nativeExit = $LASTEXITCODE
  $last = Get-History -Count 1
  $isBootstrap = $null -ne $last -and ([string]$last.CommandLine).Contains('TOOLS_DESKTOP_INTEGRATION')
  if ($Global:__ToolsDesktopFirstPrompt -or $isBootstrap) {{
    if ($null -ne $last) {{
      $Global:__ToolsDesktopLastHistoryId = $last.Id
    }}
    $Global:__ToolsDesktopFirstPrompt = $false
  }} elseif ($null -ne $last -and $last.Id -ne $Global:__ToolsDesktopLastHistoryId) {{
    $exitCode = if ($lastSucceeded) {{ 0 }} elseif ($null -ne $nativeExit) {{ $nativeExit }} else {{ -1 }}
    $commandBytes = [Text.Encoding]::UTF8.GetBytes([string]$last.CommandLine)
    $command = [Convert]::ToBase64String($commandBytes)
    [Console]::Write(([string]$Global:__ToolsDesktopEsc + "]633;D;" + $Global:__ToolsDesktopNonce + ";" + $exitCode + ";" + $command + [string]$Global:__ToolsDesktopBel))
    $Global:__ToolsDesktopLastHistoryId = $last.Id
  }}
  $location = [string]$executionContext.SessionState.Path.CurrentLocation
  $cwd = [Convert]::ToBase64String([Text.Encoding]::UTF8.GetBytes($location))
  [Console]::Write(([string]$Global:__ToolsDesktopEsc + "]633;A;" + $Global:__ToolsDesktopNonce + ";" + $cwd + [string]$Global:__ToolsDesktopBel))
  $rendered = & $Global:__ToolsDesktopOriginalPrompt
  return ([string]$rendered + [string]$Global:__ToolsDesktopEsc + "]633;B;" + $Global:__ToolsDesktopNonce + [string]$Global:__ToolsDesktopBel)
}}
"#
    )
}

fn wsl_bash_integration_script(nonce: &str) -> String {
    format!(
        r#"
rm -f -- "${{BASH_SOURCE[0]}}"
export TERM='{TERMINAL_TYPE}'
export TERM_PROGRAM='{TERMINAL_PROGRAM}'
export TERM_PROGRAM_VERSION='{TERMINAL_PROGRAM_VERSION}'
export COLORTERM='{COLOR_TERMINAL}'
unset WT_SESSION WT_PROFILE_ID
if [[ -r "$HOME/.bashrc" ]]; then
  source "$HOME/.bashrc"
fi
__tools_desktop_emit_cwd() {{
  builtin printf '\033]633;W;{nonce};%s;%s\007' "${{WSL_DISTRO_NAME:-}}" "$PWD"
}}
if [[ "$(declare -p PROMPT_COMMAND 2>/dev/null)" == "declare -a"* ]]; then
  PROMPT_COMMAND+=(__tools_desktop_emit_cwd)
else
  PROMPT_COMMAND="${{PROMPT_COMMAND:+$PROMPT_COMMAND; }}__tools_desktop_emit_cwd"
fi
PS1="${{PS1-}}"'\[\033]633;B;{nonce}\007\]'
"#,
    )
}

#[cfg(test)]
mod tests {
    use super::{
        COLOR_TERMINAL, TERMINAL_PROGRAM, TERMINAL_PROGRAM_VERSION, TERMINAL_TYPE, capabilities,
        configure_terminal_environment, path_for_wsl_argument, powershell_integration_script,
        wsl_bash_integration_script,
    };
    use crate::contracts::ShellKind;
    use portable_pty::CommandBuilder;

    #[test]
    fn converts_valid_windows_locations_for_wsl() {
        assert_eq!(
            path_for_wsl_argument(r"C:\Users\测试").unwrap(),
            "/mnt/c/Users/测试"
        );
        assert_eq!(
            path_for_wsl_argument(r"\\wsl.localhost\Ubuntu\home\user").unwrap(),
            "/home/user"
        );
        assert_eq!(
            path_for_wsl_argument(r"\\?\UNC\wsl.localhost\Ubuntu\home\user").unwrap(),
            "/home/user"
        );
        assert_eq!(path_for_wsl_argument("/srv/app").unwrap(), "/srv/app");
    }

    #[test]
    fn enables_command_blocks_only_for_integrated_windows_shells() {
        assert!(capabilities(ShellKind::WindowsPowerShell).command_blocks);
        assert!(capabilities(ShellKind::Cmd).command_blocks);
        assert!(!capabilities(ShellKind::WslDefault).command_blocks);
        assert!(capabilities(ShellKind::WslDefault).cwd_tracking);
        let script = powershell_integration_script("trusted");
        assert!(script.contains("633;D;"));
        assert!(script.contains("[char]27"));
        assert!(script.contains("[char]7"));
        assert!(script.contains("__ToolsDesktopFirstPrompt"));
        assert!(script.contains("isBootstrap"));
        assert!(!script.contains("`e]633"));
        let wsl_script = wsl_bash_integration_script("trusted");
        assert!(wsl_script.contains("633;W;trusted"));
        assert!(wsl_script.contains("PROMPT_COMMAND"));
        assert!(wsl_script.contains("WSL_DISTRO_NAME"));
        assert!(wsl_script.contains(&format!("export TERM='{TERMINAL_TYPE}'")));
        assert!(wsl_script.contains(&format!("export TERM_PROGRAM='{TERMINAL_PROGRAM}'")));
        assert!(wsl_script.contains(&format!(
            "export TERM_PROGRAM_VERSION='{TERMINAL_PROGRAM_VERSION}'"
        )));
        assert!(wsl_script.contains(&format!("export COLORTERM='{COLOR_TERMINAL}'")));
        assert!(wsl_script.contains("unset WT_SESSION WT_PROFILE_ID"));
        assert!(
            wsl_script.find("rm -f").expect("cleanup") < wsl_script.find("source").expect("bashrc")
        );
    }

    #[test]
    fn local_ptys_do_not_inherit_windows_terminal_identity() {
        let mut command = CommandBuilder::new("shell");
        command.env("WT_SESSION", "parent-session");
        command.env("WT_PROFILE_ID", "parent-profile");

        configure_terminal_environment(&mut command);

        assert_eq!(
            command.get_env("TERM_PROGRAM"),
            Some(TERMINAL_PROGRAM.as_ref())
        );
        assert_eq!(
            command.get_env("TERM_PROGRAM_VERSION"),
            Some(TERMINAL_PROGRAM_VERSION.as_ref())
        );
        assert_eq!(command.get_env("COLORTERM"), Some(COLOR_TERMINAL.as_ref()));
        assert_eq!(command.get_env("WT_SESSION"), None);
        assert_eq!(command.get_env("WT_PROFILE_ID"), None);
        assert_eq!(command.get_env("TERM"), Some(TERMINAL_TYPE.as_ref()));
    }
}
