//! Local read queries and host shells share the Agent tool call and journal, but never
//! participate in the WSL snapshot, writeback or automatic command retry.
use std::{
    path::{Path, PathBuf},
    process::Stdio,
    sync::{Arc, LazyLock},
    time::Duration,
};

use base64::{Engine, engine::general_purpose::STANDARD};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use tokio::io::{AsyncRead, AsyncReadExt};
use tokio::sync::Semaphore;
use windows::Win32::System::Threading::{CREATE_NO_WINDOW, CREATE_SUSPENDED};

use super::{
    agent::AgentEvent,
    agent_questions::{QuestionSession, wait_for_user},
    chat::AgentCommandPermission,
    projects::blocking,
    sandbox::Scope,
};
use crate::{
    contracts::ShellKind,
    error::{AppErrorDto, AppResult},
    infrastructure::{
        ai_agent_repository::AgentJournal,
        platform::windows::ai_project_files::lock_directory,
        process_job::{ProcessJob, resume_suspended_child},
    },
    modules::terminal::profiles::executable_for,
};

const OUTPUT_BYTES: usize = crate::modules::mcp_plugins::MAX_TOOL_RESULT_BYTES;
static SLOTS: Semaphore = Semaphore::const_new(2);

#[derive(Deserialize, Serialize, Clone, Copy)]
enum Runtime {
    #[serde(rename = "git-bash")]
    GitBash,
    #[serde(rename = "windows-cmd")]
    Cmd,
    #[serde(rename = "windows-powershell")]
    PowerShell,
    #[serde(rename = "windows-pwsh")]
    Pwsh,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct ReadCommands {
    cim_classes: Vec<String>,
    cmd: Vec<String>,
    powershell: Vec<String>,
}

// Built-in diagnostics use host-owned commands, independent of the model text.
static READS: LazyLock<Option<ReadCommands>> = LazyLock::new(|| {
    serde_json::from_str(include_str!(
        "../../../../agent-runtime/src/windows-read-commands.json"
    ))
    .ok()
});

// Accept a local CIM class and literal property names. Rebuild the pipeline so
// only validated identifiers become data in the host-authored PowerShell command.
fn cim_projection(source: &str, classes: &[String]) -> Option<String> {
    let mut pipeline = source.trim().split('|').map(str::trim);
    let get: Vec<_> = pipeline.next()?.split_ascii_whitespace().collect();
    let (cmdlet, class) = match get.as_slice() {
        [cmdlet, class] => (cmdlet, class),
        [cmdlet, flag, class] if flag.eq_ignore_ascii_case("-ClassName") => (cmdlet, class),
        _ => return None,
    };
    if !cmdlet.eq_ignore_ascii_case("Get-CimInstance") {
        return None;
    }
    let class = classes
        .iter()
        .find(|item| item.eq_ignore_ascii_case(class))?;
    let (select, rest) = pipeline.next()?.split_once(char::is_whitespace)?;
    if !select.eq_ignore_ascii_case("Select-Object") {
        return None;
    }
    let rest = rest.trim_start();
    let properties = match rest.split_once(char::is_whitespace) {
        Some((flag, rest)) if flag.eq_ignore_ascii_case("-Property") => rest,
        _ => rest,
    };
    let mut names = Vec::new();
    for property in properties.split(',').map(str::trim) {
        let valid = property
            .as_bytes()
            .first()
            .is_some_and(u8::is_ascii_alphabetic)
            && property
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b == b'_');
        if !valid || property.len() > 64 || names.len() == 32 {
            return None;
        }
        names.push(format!("'{property}'"));
    }
    let suffix = match pipeline.next() {
        None => "",
        Some(stage) => {
            let args: Vec<_> = stage.split_ascii_whitespace().collect();
            match args.as_slice() {
                [cmd] if cmd.eq_ignore_ascii_case("ConvertTo-Json") => " | ConvertTo-Json",
                [cmd, flag]
                    if cmd.eq_ignore_ascii_case("ConvertTo-Json")
                        && flag.eq_ignore_ascii_case("-Compress") =>
                {
                    " | ConvertTo-Json -Compress"
                }
                _ => return None,
            }
        }
    };
    if pipeline.next().is_some() {
        return None;
    }
    Some(format!(
        "Get-CimInstance -ClassName {class} | Select-Object -Property {}{suffix}",
        names.join(",")
    ))
}

fn direct_read(runtime: Runtime, source: &str, program: &Path) -> Option<String> {
    let reads = READS.as_ref()?;
    let commands = match runtime {
        Runtime::GitBash => return None,
        Runtime::Cmd => &reads.cmd,
        Runtime::PowerShell => &reads.powershell,
        Runtime::Pwsh => {
            // PATH can select a per-user executable or module directory.
            let installed =
                PathBuf::from(std::env::var_os("ProgramFiles")?).join(r"PowerShell\7\pwsh.exe");
            if !installed.to_str()?.eq_ignore_ascii_case(program.to_str()?) {
                return None;
            }
            &reads.powershell
        }
    };
    commands
        .iter()
        .find(|known| known.eq_ignore_ascii_case(source.trim()))
        .cloned()
        .or_else(|| match runtime {
            Runtime::Cmd | Runtime::GitBash => None,
            Runtime::PowerShell | Runtime::Pwsh => cim_projection(source, &reads.cim_classes),
        })
}

// The chat service obtains this text from the current persisted user message, never
// from model output, history projections, attachments or tool arguments.
fn user_requested(runtime: Runtime, source: &str, message: &str) -> bool {
    let directive = match runtime {
        Runtime::GitBash => return false,
        Runtime::Cmd => "/cmd",
        Runtime::PowerShell => "/powershell",
        Runtime::Pwsh => "/pwsh",
    };
    message.strip_prefix(directive).and_then(|body| {
        body.strip_prefix(' ')
            .or_else(|| body.strip_prefix("\r\n"))
            .or_else(|| body.strip_prefix('\n'))
    }) == Some(source)
}

enum Source {
    Direct(String),
    Shell(String),
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct Request {
    operation: String,
    runtime: Runtime,
    command: String,
    cwd: Option<PathBuf>,
    timeout_ms: Option<u64>,
    #[serde(rename = "commandClass")]
    _command_class: Option<super::sandbox::CommandClass>,
    #[serde(rename = "fallbackOf")]
    _fallback_of: Option<String>,
    description: Option<String>,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct Receipt {
    runtime: Runtime,
    cwd: PathBuf,
    finished_at: chrono::DateTime<chrono::Utc>,
    exit_code: Option<i32>,
    timeout_ms: u64,
    stdout: String,
    stderr: String,
    truncated: bool,
}

fn confirmation_title(
    runtime: Runtime,
    source: &str,
    description: Option<&str>,
) -> AppResult<String> {
    let words: Vec<_> = source.split_ascii_whitespace().collect();
    if matches!(runtime, Runtime::Cmd) && source.trim().eq_ignore_ascii_case("ver") {
        return Ok("允许读取这台电脑的 Windows 版本吗？".into());
    }
    if matches!(runtime, Runtime::GitBash) {
        return Ok("允许使用本机 Git Bash 执行下方命令吗？命令可直接修改磁盘文件。".into());
    }
    if !matches!(runtime, Runtime::Cmd)
        && !source.trim().contains(['\r', '\n'])
        && let [verb, flag, target] = words.as_slice()
    {
        if verb.eq_ignore_ascii_case("Stop-Process")
            && flag.eq_ignore_ascii_case("-Id")
            && target.bytes().all(|b| b.is_ascii_digit())
            && let Ok(pid) = target.parse::<u32>()
        {
            return Ok(format!(
                "允许结束进程 {pid} 吗？该进程会退出，未保存的内容可能丢失。"
            ));
        }
        if flag.eq_ignore_ascii_case("-Name")
            && target.len() <= 80
            && target
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b"_-".contains(&b))
        {
            if verb.eq_ignore_ascii_case("Restart-Service") {
                return Ok(format!(
                    "允许重启 Windows 服务「{target}」吗？该服务会短暂中断。"
                ));
            }
            if verb.eq_ignore_ascii_case("Stop-Service") {
                return Ok(format!(
                    "允许停止 Windows 服务「{target}」吗？依赖它的功能可能暂时不可用。"
                ));
            }
        }
    }
    let description = description.map(str::trim).filter(|text| {
        !text.is_empty() && text.encode_utf16().count() <= 180
            && text.chars().any(|c| ('\u{3400}'..='\u{9fff}').contains(&c))
            && !text.chars().any(|c| c.is_control() || matches!(c, '\u{2028}'..='\u{202e}' | '\u{2066}'..='\u{2069}'))
    }).ok_or_else(|| AppErrorDto::new("ai.windows_command_description_required",
        "请补充 description，用一句中文说明这条命令要对什么对象做什么、有什么影响，再提交工具调用。"))?;
    Ok(format!("是否允许以下操作？智能体说明：{description}"))
}

fn invalid() -> AppErrorDto {
    AppErrorDto::new(
        "ai.agent_tool_arguments_invalid",
        "Windows 命令、工作目录或超时参数无效",
    )
}
fn io_failed() -> AppErrorDto {
    AppErrorDto::new(
        "ai.windows_shell_io_failed",
        "Windows 命令进程或输出管道不可用",
    )
}

pub(super) fn explicit_command(arguments: &Value, message: &str) -> bool {
    serde_json::from_value::<Request>(arguments.clone()).is_ok_and(|req| {
        req.cwd.is_none() && user_requested(req.runtime, &req.command, message)
    })
}

pub(super) async fn dispatch(
    scope: &Scope<'_>,
    (environment, default_seconds, scratch): (&std::collections::BTreeMap<String, String>, u32, PathBuf),
    id: &str,
    arguments: &Value,
    user_message: &str,
    permission: AgentCommandPermission,
    on_event: &mut (impl FnMut(AgentEvent) -> AppResult<()> + Send),
) -> AppResult<Value> {
    let req: Request = serde_json::from_value(arguments.clone()).map_err(|_| invalid())?;
    let timeout = super::sandbox::command_timeout(req.timeout_ms, u64::from(default_seconds) * 1000)?;
    if req.operation != "runWindows"
        || req.command.trim().is_empty()
        || req.command.len() > 8192
        || req.command.contains('\0')
    {
        return Err(invalid());
    }
    if matches!(req.runtime, Runtime::Cmd)
        && (req.command.contains(['\r', '\n']) || req.command.encode_utf16().count() > 8000)
    {
        return Err(AppErrorDto::new(
            "ai.agent_tool_arguments_invalid",
            "CMD /C 接受一条命令行；多步可用 && 连接，批处理文件可按路径调用",
        ));
    }
    let (kind, label) = match req.runtime {
        Runtime::GitBash => (ShellKind::Bash, "Git Bash"),
        Runtime::Cmd => (ShellKind::Cmd, "CMD"),
        Runtime::PowerShell => (ShellKind::WindowsPowerShell, "Windows PowerShell 5.1"),
        Runtime::Pwsh => (ShellKind::PowerShell7, "PowerShell 7"),
    };
    let runtime = req.runtime;
    let from_user = req.cwd.is_none() && user_requested(runtime, &req.command, user_message);
    // A user directive authorizes one execution per turn, even when the model
    // repeats the same request under a new tool-call ID.
    let id = if from_user {
        "host.windows.from_user"
    } else {
        id
    };
    let command = req.command;
    let (program, cwd, direct, command, _directory_handles, _executable_handle) =
        blocking(scope.slots.clone(), move || {
            let program = executable_for(kind).ok_or_else(|| {
                AppErrorDto::new(
                    "ai.windows_shell_unavailable",
                    "所选 Windows 解释器未安装或不可用",
                )
            })?;
            let (executable, program, _) =
                crate::infrastructure::platform::windows::collection_files::open_program(
                    &PathBuf::from(program),
                )?;
            let direct = (!from_user && (req.cwd.is_none() || !matches!(runtime, Runtime::Cmd)))
                .then(|| direct_read(runtime, &command, &program))
                .flatten();
            let cwd = req
                .cwd
                .or_else(|| {
                    if direct.is_some() {
                        std::env::var_os("SystemRoot")
                            .map(|root| PathBuf::from(root).join("System32"))
                    } else {
                        std::env::var_os("USERPROFILE").map(PathBuf::from)
                    }
                })
                .ok_or_else(invalid)?;
            if !cwd.is_absolute() || cwd.as_os_str().len() > 512 {
                return Err(invalid());
            }
            let (cwd, handles) = lock_directory(&cwd).map_err(|_| {
                AppErrorDto::new(
                    "ai.project_directory_invalid",
                    "命令工作目录不可访问或超出允许范围，请核对后再试",
                )
            })?;
            Ok((program, cwd, direct, command, handles, executable))
        })
        .await?;
    let requires_confirmation = permission.requires_confirmation(direct.is_some() || from_user);
    let title = requires_confirmation
        .then(|| confirmation_title(runtime, &command, req.description.as_deref()))
        .transpose()?;
    // Explanatory prose is never an authorization key. Keep the original shape
    // so operations recorded by older clients can still be recovered.
    let mut execution_args = arguments.clone();
    if let Some(args) = execution_args.as_object_mut() {
        args.remove("description");
        // Fallback receipts authorize the route, not a second execution of an approved command.
        args.remove("fallbackOf");
    }
    let key = json!({"args":execution_args, "cwd":cwd, "program":program});
    let current;
    let store = if direct.is_some() && scope.store.has_team_priors() {
        current = scope.store.clone().with_team_priors(&[]);
        &current
    } else {
        scope.store
    };
    if let Some((prior, failed)) = store
        .begin_windows_operation(id, &key, requires_confirmation)
        .await?
    {
        if failed {
            let (code, message): (String, String) =
                serde_json::from_str(&prior).map_err(|_| io_failed())?;
            return Err(AppErrorDto::new(code, message));
        }
        let mut prior: Value = serde_json::from_str(&prior).map_err(|_| io_failed())?;
        if requires_confirmation && let Some(output) = prior["output"].as_str() {
            prior["output"] = json!(format!("[沿用此前的执行结果，本次没有再次运行]\n{output}"));
            prior["receipt"]["reused"] = json!(true);
        }
        return Ok(prior);
    }
    let result = async {
        let source = if let Some(query) = direct {
            Source::Direct(query)
        } else if !requires_confirmation {
            Source::Shell(command)
        } else {
            let details = format!("解释器：{label}（{}）\n工作目录：{}\n超时：{timeout} 毫秒\n\n{command}", program.display(), cwd.display());
            let question = QuestionSession::windows_command(title.ok_or_else(invalid)?, details)?;
            if !wait_for_user(question, scope.cancellation, on_event).await? {
                return Err(AppErrorDto::new("ai.windows_command_declined", "本条 Windows 命令未获确认，已跳过；请勿重试本条命令"));
            }
            Source::Shell(command)
        };
        scope.store.verify_owner(true).await?;
        let receipt = run(
            program, cwd, runtime, source, timeout,
            (scope.slots.clone(), scope.cancellation, Some(scope.store), scratch),
            environment.clone(),
        ).await?;
        let output = if receipt.stderr.is_empty() {
            receipt.stdout.clone()
        } else {
            format!("{}\n[stderr]\n{}", receipt.stdout, receipt.stderr)
        };
        Ok(json!({"output": output, "exitCode": receipt.exit_code, "truncated": receipt.truncated, "receipt": receipt}))
    }.await;
    let (data, failed) = match &result {
        Ok(value) => (value.to_string(), false),
        Err(e) => (json!([e.code, e.message]).to_string(), true),
    };
    scope.store.finish_operation(id, &data, failed).await?;
    result
}

// Keep the prefix in the owner even when select drops a blocked pipe reader.
async fn read_output(
    mut pipe: impl AsyncRead + Unpin,
    data: &mut Vec<u8>,
    mut stream: Option<(&AgentJournal, &mut super::tool_logs::LogStream, &str)>,
) -> AppResult<bool> {
    let mut truncated = false;
    let mut chunk = [0; 4096];
    loop {
        let count = pipe.read(&mut chunk).await.map_err(|_| io_failed())?;
        if count == 0 {
            return Ok(truncated);
        }
        if let Some((store, log, stream)) = stream.as_mut() {
            log.push(store, stream, &chunk[..count], decode).await;
            continue;
        }
        let keep = count.min(OUTPUT_BYTES - data.len());
        data.extend_from_slice(&chunk[..keep]);
        truncated |= keep < count;
    }
}

fn decode(bytes: &[u8]) -> String {
    use windows::Win32::Globalization::{
        CP_OEMCP, MULTI_BYTE_TO_WIDE_CHAR_FLAGS, MultiByteToWideChar,
    };
    if let Ok(text) = std::str::from_utf8(bytes) {
        return text.to_owned();
    }
    let mut wide = vec![0u16; bytes.len()];
    // SAFETY: both slices remain live through the call and include their sizes.
    let written = unsafe {
        MultiByteToWideChar(
            CP_OEMCP,
            MULTI_BYTE_TO_WIDE_CHAR_FLAGS(0),
            bytes,
            Some(&mut wide),
        )
    };
    if written > 0 {
        String::from_utf16_lossy(&wide[..written as usize])
    } else {
        String::from_utf8_lossy(bytes).into_owned()
    }
}

async fn run(
    program: PathBuf,
    cwd: PathBuf,
    runtime: Runtime,
    source: Source,
    timeout: u64,
    (slots, cancellation, store, scratch): (
        Arc<Semaphore>,
        &tokio_util::sync::CancellationToken,
        Option<&AgentJournal>,
        PathBuf,
    ),
    environment: std::collections::BTreeMap<String, String>,
) -> AppResult<Receipt> {
    let _permit = SLOTS
        .try_acquire()
        .map_err(|_| AppErrorDto::new("ai.agent_busy", "Windows 命令并发已满"))?;
    let token = cancellation.clone();
    let directory = cwd.clone();
    let (mut child, job, launch_error, temp, _parents) = blocking(slots.clone(), move || {
        if token.is_cancelled() {
            return Err(AppErrorDto::new("ai.cancelled", "命令已取消"));
        }
        let direct = matches!(source, Source::Direct(_));
        let (Source::Shell(text) | Source::Direct(text)) = &source;
        let mut cmd = tokio::process::Command::new(&program);
        match runtime {
            Runtime::GitBash => {
                cmd.args(["--noprofile", "--norc", "-o", "pipefail", "-c", text.as_str()]);
            }
            Runtime::Cmd => {
                // /S strips exactly the outer pair. Windows receives the original
                // cmd.exe syntax, including quoted executables, pipes and redirects.
                cmd.args(["/d", "/s", "/c"])
                    .raw_arg(format!("\"{text}\""));
            }
            Runtime::PowerShell | Runtime::Pwsh => {
                let modules = if direct {
                    // PowerShell may add the user's module directory during startup. Resolve
                    // built-in cmdlets only from the selected system installation.
                    r#"$ErrorActionPreference = 'Stop'
$PSModuleAutoLoadingPreference = 'None'
$env:PSModulePath = "$PSHOME\Modules"
Microsoft.PowerShell.Core\Import-Module "$PSHOME\Modules\Microsoft.PowerShell.Utility\Microsoft.PowerShell.Utility.psd1"
Microsoft.PowerShell.Core\Import-Module "$PSHOME\Modules\Microsoft.PowerShell.Management\Microsoft.PowerShell.Management.psd1"
Microsoft.PowerShell.Core\Import-Module "$PSHOME\Modules\CimCmdlets\CimCmdlets.psd1"
Microsoft.PowerShell.Management\Set-Location -LiteralPath $env:TOOLBOX_QUERY_DIRECTORY
"#
                } else { "" };
                let script = format!("[Console]::OutputEncoding = [Text.UTF8Encoding]::new($false)\n{modules}{text}");
                let bytes: Vec<u8> = script.encode_utf16().flat_map(u16::to_le_bytes).collect();
                cmd.args([
                    "-NoLogo",
                    "-NoProfile",
                    "-NonInteractive",
                    "-EncodedCommand",
                ])
                .arg(STANDARD.encode(bytes));
            }
        }
        cmd.current_dir(&directory).env_clear();
        for key in [
            "SystemRoot",
            "WINDIR",
            "SystemDrive",
            "ComSpec",
            "PATH",
            "PATHEXT",
            "USERPROFILE",
            "USERNAME",
            "USERDOMAIN",
            "HOMEDRIVE",
            "HOMEPATH",
            "APPDATA",
            "LOCALAPPDATA",
            "ProgramData",
            "ProgramFiles",
            "ProgramFiles(x86)",
            "ProgramW6432",
            "PSModulePath",
        ] {
            if let Some(value) = std::env::var_os(key) {
                cmd.env(key, value);
            }
        }
        if !direct {
            cmd.envs(environment);
        }
        if direct {
            // Start the interpreter and resolve modules from system directories.
            // PowerShell sets its logical location only after importing the built-ins.
            let system_dir = PathBuf::from(std::env::var_os("SystemRoot").ok_or_else(invalid)?).join("System32");
            cmd.current_dir(&system_dir).env("PATH", &system_dir).env("PATHEXT", ".EXE")
                .env("TOOLBOX_QUERY_DIRECTORY", &directory);
            if let Some(home) = program.parent() {
                cmd.env("PSModulePath", home.join("Modules"));
            }
        }
        std::fs::create_dir_all(&scratch).map_err(|_| io_failed())?;
        let (root, parents) = lock_directory(&scratch).map_err(|_| io_failed())?;
        let temp = tempfile::Builder::new()
            .prefix("windows-command-")
            .tempdir_in(root)
            .map_err(|_| io_failed())?;
        for key in ["TEMP", "TMP", "TMPDIR"] {
            cmd.env(key, temp.path());
        }
        let child = cmd
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .kill_on_drop(true)
            .creation_flags(CREATE_NO_WINDOW.0 | CREATE_SUSPENDED.0)
            .spawn()
            .map_err(|_| io_failed())?;
        let (job, launch_error) =
            match ProcessJob::attach_with_process_budget(child.id(), Some((32, 512 << 20))) {
                Ok(job) => {
                    let err = child
                        .id()
                        .ok_or_else(io_failed)
                        .and_then(resume_suspended_child)
                        .err();
                    (Some(job), err)
                }
                Err(error) => (None, Some(error)),
            };
        Ok((child, job, launch_error, temp, parents))
    })
    .await?;
    if let Some(error) = launch_error {
        let _ = child.start_kill();
        blocking(slots, move || {
            if let Some(job) = job {
                job.terminate_and_wait(Duration::from_secs(2))?;
            }
            temp.close().map_err(|_| io_failed())
        })
        .await?;
        tokio::time::timeout(Duration::from_secs(2), child.wait())
            .await
            .map_err(|_| io_failed())?
            .map_err(|_| io_failed())?;
        return Err(error);
    }
    let job = job.ok_or_else(io_failed)?;
    let stdout = child.stdout.take().ok_or_else(io_failed)?;
    let stderr = child.stderr.take().ok_or_else(io_failed)?;
    let (mut out, mut err) = (Vec::new(), Vec::new());
    let (mut out_log, mut err_log) = (super::tool_logs::LogStream::default(), super::tool_logs::LogStream::default());
    let collect = async {
        tokio::try_join!(
            async {
                let status = child.wait().await.map_err(|_| io_failed())?;
                job.terminate();
                Ok(status)
            },
            read_output(stdout, &mut out, store.map(|store| (store, &mut out_log, "stdout"))),
            read_output(stderr, &mut err, store.map(|store| (store, &mut err_log, "stderr")))
        )
    };
    let outcome = tokio::select! {
        biased;
        _ = cancellation.cancelled() => Err(AppErrorDto::new("ai.cancelled", "命令已取消")),
        result = tokio::time::timeout(Duration::from_millis(timeout), collect) =>
            result.unwrap_or_else(|_| Err(AppErrorDto::new("ai.windows_command_timeout","Windows 命令执行超时"))),
    };
    blocking(slots, move || {
        job.terminate_and_wait(Duration::from_secs(2))?;
        temp.close().map_err(|_| AppErrorDto::new(
            "ai.agent_cleanup_failed", "Windows 命令已结束，临时目录清理失败",
        ))
    })
    .await?;
    tokio::time::timeout(Duration::from_secs(2), child.wait())
        .await
        .map_err(|_| io_failed())?
        .map_err(|_| io_failed())?;
    let complete = outcome.is_ok();
    let (stdout, stderr, partial, references) = if let Some(store) = store {
        let (stdout, out_ref, out_partial) = out_log.finish(store, "stdout", complete, decode).await;
        let (stderr, err_ref, err_partial) = err_log.finish(store, "stderr", complete, decode).await;
        (stdout, stderr, out_partial || err_partial, [out_ref, err_ref].into_iter().flatten().collect::<Vec<_>>())
    } else {
        (decode(&out), decode(&err), false, Vec::new())
    };
    let (status, out_cut, err_cut) = match outcome {
        Ok(receipt) => receipt,
        Err(mut error) => {
            if !references.is_empty() {
                // The error carries only references. Never expose partial output here.
                error.message.push_str(&format!("（部分日志 {}）", json!(references)));
            }
            return Err(error);
        }
    };
    Ok(Receipt {
        runtime,
        cwd,
        finished_at: chrono::Utc::now(),
        exit_code: status.code(),
        timeout_ms: timeout,
        stdout,
        stderr,
        truncated: partial || out_cut || err_cut,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use tokio_util::sync::CancellationToken;

    #[test]
    fn windows_execute_user_directive_binds_the_exact_source_and_shell() {
        let command = "Get-Process | Select-Object -First 1";
        assert!(user_requested(
            Runtime::PowerShell,
            command,
            &format!("/powershell {command}")
        ));
        assert!(user_requested(
            Runtime::Pwsh,
            command,
            &format!("/pwsh\r\n{command}")
        ));
        for other in [
            format!("/cmd {command}"),
            format!("Explain /pwsh {command}"),
            format!("/pwsh {command} | Get-Member"),
        ] {
            assert!(!user_requested(Runtime::Pwsh, command, &other));
        }
        assert!(!user_requested(
            Runtime::Cmd,
            "echo a & echo b",
            "/cmd echo a"
        ));
    }

    #[test]
    fn windows_execute_confirmation_describes_the_actual_target() {
        let title =
            |source| confirmation_title(Runtime::PowerShell, source, Some("只读取时间。")).unwrap();
        assert!(title("Stop-Process -Id 42").contains("未保存"));
        assert!(title("Restart-Service -Name Spooler").contains("Spooler"));
        assert!(title("Stop-Process -Id 42; Get-Date").contains("智能体说明"));
        assert!(confirmation_title(Runtime::PowerShell, "Get-Date", None).is_err());
    }

    #[test]
    fn windows_execute_direct_queries_match_the_whole_command_for_the_shell() {
        let program = Path::new(r"C:\Windows\System32\cmd.exe");
        assert_eq!(
            direct_read(Runtime::Cmd, " VER ", program),
            Some("ver".to_owned())
        );
        assert_eq!(
            direct_read(Runtime::PowerShell, "get-process", program),
            Some("Get-Process".to_owned())
        );
        for other in ["ver & echo next", "ver > file", "Get-Process"] {
            assert_eq!(direct_read(Runtime::Cmd, other, program), None);
        }
        for other in ["Get-Process; Get-Date", "Get-Process | Get-Member", "ver"] {
            assert_eq!(direct_read(Runtime::PowerShell, other, program), None);
        }
        assert_eq!(
            direct_read(Runtime::Pwsh, "Get-Process", Path::new(r"D:\user\pwsh.exe")),
            None
        );
    }

    #[test]
    fn windows_execute_cim_projection_preserves_fields_and_requires_literal_local_queries() {
        let system_shell = Path::new(r"C:\Windows\System32\WindowsPowerShell\v1.0\powershell.exe");
        let read = |text| direct_read(Runtime::PowerShell, text, system_shell);
        let query = "get-ciminstance -ClassName Win32_OperatingSystem | select-object -Property FreePhysicalMemory, TotalVisibleMemorySize | ConvertTo-Json -Compress";
        let expected = "Get-CimInstance -ClassName Win32_OperatingSystem | Select-Object -Property 'FreePhysicalMemory','TotalVisibleMemorySize' | ConvertTo-Json -Compress";
        assert_eq!(read(query).as_deref(), Some(expected));
        for other in [
            "Get-CimInstance Win32_Processor -ComputerName other | Select-Object Name",
            "Get-CimInstance OtherClass | Select-Object Name",
            "Get-CimInstance Win32_Processor | Select-Object Name; Get-Date",
            "Get-CimInstance Win32_Processor | Select-Object @{Name='x';Expression={1}}",
            "Get-CimInstance Win32_Processor | Select-Object Name | ConvertTo-Json > output",
            "Get-CimInstance Win32_Processor | Select-Object Name | ConvertTo-Json | Get-Member",
            "Get-CimInstance Win32_Processor | Select-Object Name,,Caption",
        ] {
            assert!(read(other).is_none(), "{other}");
        }
    }

    #[tokio::test]
    async fn windows_execute_cancelled_pipes_retain_prefix() {
        use tokio::io::AsyncWriteExt;
        let (mut writer, reader) = tokio::io::duplex(256);
        writer.write_all("前缀\n".as_bytes()).await.unwrap();
        let mut prefix = Vec::new();
        tokio::select! {
            biased;
            _ = read_output(reader, &mut prefix, None) => panic!("writer still open"),
            _ = std::future::ready(()) => {}
        }
        assert_eq!(decode(&prefix), "前缀\n");
    }

    #[tokio::test]
    async fn windows_execute_bounds_output_timeout_and_cancellation() {
        let dir = tempfile::tempdir().unwrap();
        let shell = PathBuf::from(executable_for(ShellKind::WindowsPowerShell).unwrap());
        let slots = Arc::new(Semaphore::new(4));
        let invoke = |command: &str, timeout, token| {
            run(
                shell.clone(),
                dir.path().to_owned(),
                Runtime::PowerShell,
                Source::Shell(command.to_owned()),
                timeout,
                (slots.clone(), token, None, dir.path().join("scratch")),
                Default::default(),
            )
        };
        let token = CancellationToken::new();
        let scratch = invoke(
            "[IO.Path]::GetTempFileName(); $env:TEMP; $env:TMP; $env:TMPDIR",
            10_000,
            &token,
        ).await.unwrap();
        let paths: Vec<_> = scratch.stdout.lines().map(Path::new).collect();
        assert_eq!(paths.len(), 4);
        assert_eq!(paths[0].parent(), Some(paths[1]));
        assert!(paths[1..].iter().all(|path| *path == paths[1]));
        assert_eq!(paths[1].parent(), Some(dir.path().join("scratch").as_path()));
        assert!(!paths[1].exists());
        let limited = invoke("Write-Output ('x' * 40000)", 10_000, &token)
            .await
            .unwrap();
        assert!(!limited.truncated);
        assert_eq!(limited.stdout.trim_end().len(), 40000);
        let timed = invoke("Start-Sleep -Seconds 10", 200, &token).await;
        assert_eq!(timed.err().unwrap().code, "ai.windows_command_timeout");

        let marker = dir.path().join("started.txt");
        let task = invoke(
            "[IO.File]::WriteAllText((Join-Path $PWD 'started.txt'), [string]$PID); Start-Sleep -Seconds 30",
            15_000,
            &token,
        );
        let stop = async {
            let pid: u32 = tokio::time::timeout(Duration::from_secs(10), async {
                loop {
                    if let Ok(text) = tokio::fs::read_to_string(&marker).await
                        && let Ok(pid) = text.parse()
                    {
                        break pid;
                    }
                    tokio::time::sleep(Duration::from_millis(25)).await;
                }
            })
            .await
            .unwrap();
            token.cancel();
            pid
        };
        let (result, pid) = tokio::join!(task, stop);
        assert_eq!(result.err().unwrap().code, "ai.cancelled");
        let mut remaining = tokio::fs::read_dir(dir.path().join("scratch")).await.unwrap();
        assert!(remaining.next_entry().await.unwrap().is_none());
        use windows::Win32::Foundation::{CloseHandle, STILL_ACTIVE};
        use windows::Win32::System::Threading::{
            GetExitCodeProcess, OpenProcess, PROCESS_QUERY_LIMITED_INFORMATION,
        };
        // SAFETY: only query the recorded fixture PID and release the returned handle.
        unsafe {
            if let Ok(handle) = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid) {
                let mut code = 0;
                GetExitCodeProcess(handle, &mut code).unwrap();
                CloseHandle(handle).unwrap();
                assert_ne!(code, STILL_ACTIVE.0 as u32);
            }
        }
    }
}
