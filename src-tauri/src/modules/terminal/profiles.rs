use std::ffi::OsString;
use std::path::{Path, PathBuf};

use base64::Engine;
use portable_pty::CommandBuilder;

use crate::contracts::{ShellCapabilities, ShellKind, ShellProfile};
use crate::error::{AppErrorDto, AppResult};
use crate::modules::windows_path::{
    is_unc_path, normalize_wsl_unc_path, wsl_distribution_for_path,
};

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

pub fn resolve_shell(
    kind: ShellKind,
    requested_cwd: Option<&str>,
    separate_wsl_prompt: bool,
) -> AppResult<ResolvedShell> {
    let executable = executable_for(kind)
        .ok_or_else(|| AppErrorDto::new("terminal.profile_unavailable", "所选 Shell 当前不可用"))?;
    let nonce = uuid::Uuid::new_v4().simple().to_string();
    let initial_cwd = resolve_initial_cwd(kind, requested_cwd, &executable)?;
    let mut command = CommandBuilder::new(executable);

    match kind {
        ShellKind::PowerShell7 | ShellKind::WindowsPowerShell => {
            let mut script = powershell_integration_script(&nonce);
            if let Some(cwd) = initial_cwd
                .as_deref()
                .filter(|path| normalize_wsl_unc_path(path).is_some())
            {
                command.env("TOOLS_DESKTOP_WSL_CWD", cwd);
                script.insert_str(0, "try { Set-Location -LiteralPath $env:TOOLS_DESKTOP_WSL_CWD -ErrorAction Stop } finally { Remove-Item Env:TOOLS_DESKTOP_WSL_CWD }\n");
            }
            let encoded = base64::engine::general_purpose::STANDARD.encode(script.as_bytes());
            command.env("TOOLS_DESKTOP_INTEGRATION", encoded);
            command.args([
                "-NoLogo",
                "-NoExit",
                "-Command",
                "try { $__td=[Text.Encoding]::UTF8.GetString([Convert]::FromBase64String($env:TOOLS_DESKTOP_INTEGRATION)); Invoke-Expression $__td } finally { Remove-Item Env:TOOLS_DESKTOP_INTEGRATION -ErrorAction SilentlyContinue; Remove-Variable __td -ErrorAction SilentlyContinue }",
            ]);
            if let Some(cwd) = initial_cwd
                .as_deref()
                .filter(|path| normalize_wsl_unc_path(path).is_none())
            {
                command.cwd(cwd);
            }
        }
        ShellKind::Cmd => {
            let prompt =
                format!("$E]633;D;{nonce}$E\\$E]633;A;{nonce};$P$E\\$P$G$E]633;B;{nonce}$E\\");
            command.env("PROMPT", prompt);
            command.args(["/D"]);
            if let Some(cwd) = &initial_cwd {
                if normalize_wsl_unc_path(cwd).is_some() {
                    // CMD uses a temporary drive for UNC paths. Delayed expansion
                    // passes spaces and shell metacharacters as literal path data.
                    command.env("TOOLS_DESKTOP_WSL_CWD", cwd);
                    command.args([
                        "/E:ON",
                        "/V:ON",
                        "/K",
                        "pushd",
                        "!TOOLS_DESKTOP_WSL_CWD!",
                        "||",
                        "exit",
                        "/b",
                        "1",
                    ]);
                } else {
                    command.cwd(cwd);
                }
            }
        }
        ShellKind::Bash => {
            // Rearm command capture only when the interactive shell returns to its
            // prompt. Nested programs must not inherit our prompt marker.
            command.env("PROMPT_COMMAND", bash_prompt_command(&nonce));
            command.args(["--login", "-i"]);
            if let Some(cwd) = &initial_cwd {
                command.cwd(cwd);
            }
        }
        ShellKind::WslDefault => {
            if let Some(distribution) = requested_cwd
                .map(Path::new)
                .and_then(wsl_distribution_for_path)
            {
                command.args(["--distribution", &distribution]);
            }
            let requested = requested_cwd
                .map(path_for_wsl_argument)
                .transpose()?
                .unwrap_or_else(|| "~".to_string());
            let integration = wsl_bash_integration_script(&nonce, separate_wsl_prompt);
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
fn installed_git_bash() -> Option<PathBuf> {
    use winreg::RegKey;
    use winreg::enums::{
        HKEY_CURRENT_USER, HKEY_LOCAL_MACHINE, KEY_READ, KEY_WOW64_32KEY, KEY_WOW64_64KEY,
    };

    let registered = [HKEY_CURRENT_USER, HKEY_LOCAL_MACHINE]
        .into_iter()
        .flat_map(|hive| {
            [KEY_WOW64_64KEY, KEY_WOW64_32KEY]
                .into_iter()
                .filter_map(move |view| {
                    RegKey::predef(hive)
                        .open_subkey_with_flags(r"SOFTWARE\GitForWindows", KEY_READ | view)
                        .ok()?
                        .get_value::<OsString, _>("InstallPath")
                        .ok()
                        .map(PathBuf::from)
                })
        });
    let standard = ["ProgramFiles", "ProgramFiles(x86)", "ProgramW6432"]
        .into_iter()
        .filter_map(std::env::var_os)
        .map(|path| PathBuf::from(path).join("Git"))
        .chain(std::env::var_os("LOCALAPPDATA").map(|p| PathBuf::from(p).join("Programs/Git")));
    let paths = std::env::var_os("PATH").unwrap_or_default();
    find_git_bash(registered.chain(standard), std::env::split_paths(&paths))
}

// System32/bash.exe starts WSL. Require Bash and Git from the same installation,
// even when PATH contains only Git/cmd or the portable distribution's usr/bin.
#[cfg(any(windows, test))]
fn find_git_bash(
    roots: impl Iterator<Item = PathBuf>,
    paths: impl Iterator<Item = PathBuf>,
) -> Option<PathBuf> {
    let candidates = paths.flat_map(|path| {
        let parent = path.parent().map(Path::to_path_buf);
        let grandparent = parent.as_deref().and_then(Path::parent).map(Path::to_path_buf);
        [Some(path), parent, grandparent].into_iter().flatten()
    });
    let mut seen = std::collections::HashSet::new();
    roots.chain(candidates).find_map(|root| {
        if !root.is_absolute() || is_unc_path(&root) || !seen.insert(root.clone()) {
            return None;
        }
        let bash = root.join("bin/bash.exe");
        (bash.is_file() && root.join("cmd/git.exe").is_file()).then_some(bash)
    })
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
        ShellKind::Bash => installed_git_bash().map(PathBuf::into_os_string),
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
    // Windows 10 ConPTY dropped the entire OSC for a 160-byte command. With
    // 120 raw bytes, the base64, nonce, byte offset and delimiters fit together.
    format!(
        r#"
$Global:__ToolsDesktopNonce = '{nonce}'
$Global:__ToolsDesktopLastHistoryId = -1
$Global:__ToolsDesktopFirstPrompt = $true
$Global:__ToolsDesktopEsc = [char]27
$Global:__ToolsDesktopBel = [char]7
$Global:__ToolsDesktopOriginalPrompt = $function:prompt
$Global:__ToolsDesktopFragments = {{
  param([string]$field, [byte[]]$bytes)
  for ($offset = 0; $offset -lt $bytes.Length; $offset += 120) {{
    $chunk = [Convert]::ToBase64String($bytes, $offset, [Math]::Min(120, $bytes.Length - $offset))
    [Console]::Write(([string]$Global:__ToolsDesktopEsc + "]633;F;" + $Global:__ToolsDesktopNonce + ";" + $field + ";" + $offset + ";" + $chunk + [string]$Global:__ToolsDesktopBel))
  }}
  return ("@" + $bytes.Length)
}}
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
    $command = if ($commandBytes.Length -le 120) {{ [Convert]::ToBase64String($commandBytes) }} else {{ & $Global:__ToolsDesktopFragments 'D' $commandBytes }}
    [Console]::Write(([string]$Global:__ToolsDesktopEsc + "]633;D;" + $Global:__ToolsDesktopNonce + ";" + $exitCode + ";" + $command + [string]$Global:__ToolsDesktopBel))
    $Global:__ToolsDesktopLastHistoryId = $last.Id
  }}
  $location = [string]$executionContext.SessionState.Path.CurrentLocation
  $cwdBytes = [Text.Encoding]::UTF8.GetBytes($location)
  $cwd = if ($cwdBytes.Length -le 120) {{ [Convert]::ToBase64String($cwdBytes) }} else {{ & $Global:__ToolsDesktopFragments 'A' $cwdBytes }}
  [Console]::Write(([string]$Global:__ToolsDesktopEsc + "]633;A;" + $Global:__ToolsDesktopNonce + ";" + $cwd + [string]$Global:__ToolsDesktopBel))
  $rendered = & $Global:__ToolsDesktopOriginalPrompt
  return ([string]$rendered + [string]$Global:__ToolsDesktopEsc + "]633;B;" + $Global:__ToolsDesktopNonce + [string]$Global:__ToolsDesktopBel)
}}
"#
    )
}

fn bash_prompt_command(nonce: &str) -> String {
    format!(r"export -n PROMPT_COMMAND; builtin printf '\033]633;B;{nonce}\007'")
}

fn wsl_bash_integration_script(nonce: &str, separate_prompt: bool) -> String {
    // Legacy ConPTY rewraps the path before Readline repaints the old prompt
    // position. Keep the directory outside its editable line. Match the final
    // dollar escape, leaving any OSC title and colour escapes intact.
    let prompt_layout = if separate_prompt {
        r#"if [[ "${PS1-}" == *'\w'*'\$ ' && "$PS1" != *'\n'* && "$PS1" != *$'\n'* ]]; then
  PS1="${PS1%'\$ '}"'\n\$ '
fi"#
    } else {
        ""
    };
    format!(
        r#"
rm -f -- "${{BASH_SOURCE[0]}}"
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
{prompt_layout}
PS1="${{PS1-}}"'\[\033]633;B;{nonce}\007\]'
"#,
    )
}

#[cfg(test)]
mod tests {
    use super::{
        capabilities, path_for_wsl_argument, powershell_integration_script,
        wsl_bash_integration_script, wsl_distribution_for_path,
    };
    use crate::contracts::ShellKind;

    #[test]
    fn git_bash_discovery_skips_wsl_and_resolves_custom_installations() {
        use super::find_git_bash;
        let fixture = tempfile::tempdir().unwrap();
        let system = fixture.path().join("Windows/System32");
        let git = fixture.path().join("Tools with spaces/Portable");
        for directory in [&system, &git.join("bin"), &git.join("cmd")] {
            std::fs::create_dir_all(directory).unwrap();
        }
        std::fs::write(system.join("bash.exe"), []).unwrap();
        std::fs::write(git.join("bin/bash.exe"), []).unwrap();
        let lookup = |roots: Vec<std::path::PathBuf>, paths: Vec<std::path::PathBuf>| {
            find_git_bash(roots.into_iter(), paths.into_iter())
        };
        assert_eq!(lookup(vec![], vec![system.clone(), git.join("bin")]), None);
        std::fs::write(git.join("cmd/git.exe"), []).unwrap();
        let expected = Some(git.join("bin/bash.exe"));
        assert_eq!(lookup(vec![git.clone()], vec![]), expected);
        for subdir in ["cmd", "bin", "usr/bin", "mingw64/bin"] {
            assert_eq!(lookup(vec![], vec![system.clone(), git.join(subdir)]), expected);
        }
    }

    #[test]
    fn uses_the_distribution_from_the_project_unc_path() {
        assert_eq!(
            wsl_distribution_for_path(std::path::Path::new(
                r"\\wsl.localhost\Ubuntu-24.04\home\user"
            ))
            .as_deref(),
            Some("Ubuntu-24.04"),
        );
        assert_eq!(
            wsl_distribution_for_path(std::path::Path::new(r"\\?\UNC\wsl$\Debian\root")).as_deref(),
            Some("Debian"),
        );
        assert_eq!(
            wsl_distribution_for_path(std::path::Path::new(r"C:\Users\user")),
            None
        );
    }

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
    fn git_bash_signals_each_new_command_input_without_exporting_the_hook() {
        let hook = super::bash_prompt_command("trusted");
        assert!(hook.contains(r"\033]633;B;trusted\007"));
        assert!(hook.starts_with("export -n PROMPT_COMMAND;"));
    }

    #[cfg(unix)]
    #[test]
    fn wsl_prompt_keeps_colour_title_and_user_layout() {
        let script = wsl_bash_integration_script("fixture", true);
        let (_, hooks) = script
            .split_once("__tools_desktop_emit_cwd()")
            .expect("hooks");
        let test = format!(
            r#"PS1=$1
__tools_desktop_emit_cwd(){hooks}
builtin printf '%s' "$PS1""#
        );
        for (prompt, expected) in [
            (r"\u@\h:\w\$ ", r"\u@\h:\w\n\$ "),
            (
                r"\[\e]0;\w\a\]\[\033[01m\]\w\[\033[00m\]\$ ",
                r"\[\e]0;\w\a\]\[\033[01m\]\w\[\033[00m\]\n\$ ",
            ),
            (r"\w\n\$ ", r"\w\n\$ "),
            ("\\w\n\\$ ", "\\w\n\\$ "),
            (r"\w> ", r"\w> "),
            ("custom> ", "custom> "),
        ] {
            let result = std::process::Command::new("bash")
                .env_clear()
                .args(["--norc", "-c", &test, "test", prompt])
                .output()
                .expect("Bash");
            assert!(result.status.success());
            assert_eq!(
                String::from_utf8_lossy(&result.stdout),
                format!(r"{expected}\[\033]633;B;fixture\007\]")
            );
        }
    }

    #[test]
    fn enables_command_blocks_only_for_integrated_windows_shells() {
        assert!(capabilities(ShellKind::WindowsPowerShell).command_blocks);
        assert!(capabilities(ShellKind::Cmd).command_blocks);
        assert!(!capabilities(ShellKind::WslDefault).command_blocks);
        assert!(capabilities(ShellKind::WslDefault).cwd_tracking);
        let script = powershell_integration_script("trusted");
        assert!(script.contains("633;D;"));
        assert!(script.contains("633;F;"));
        assert!(script.contains("__ToolsDesktopFragments 'A' $cwdBytes"));
        assert!(script.contains("__ToolsDesktopFragments 'D' $commandBytes"));
        assert!(script.contains("[char]27"));
        assert!(script.contains("[char]7"));
        assert!(script.contains("__ToolsDesktopFirstPrompt"));
        assert!(script.contains("isBootstrap"));
        assert!(!script.contains("`e]633"));
        let wsl_script = wsl_bash_integration_script("trusted", false);
        assert!(!wsl_script.contains(r"\n\$ "));
        assert!(wsl_bash_integration_script("trusted", true).contains(r"\n\$ "));
        assert!(wsl_script.contains("633;W;trusted"));
        assert!(wsl_script.contains("PROMPT_COMMAND"));
        assert!(wsl_script.contains("WSL_DISTRO_NAME"));
        assert!(
            wsl_script.find("rm -f").expect("cleanup") < wsl_script.find("source").expect("bashrc")
        );
    }
}
