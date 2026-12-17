use std::cell::RefCell;
use std::os::windows::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::Duration;

use crate::contracts::{FileArchiveFormat, ShellKind};
use crate::error::{AppErrorDto, AppResult, ResultExt};
use crate::modules::file_browser::{actions::Operation, to_wsl_path};
use crate::modules::windows_path::wsl_distribution_for_path;
use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, POINT, WPARAM};
use windows::Win32::System::Threading::{CREATE_NEW_CONSOLE, CREATE_NO_WINDOW};
use windows::Win32::UI::Shell::{
    BHID_SFUIObject, CMF_NORMAL, CMINVOKECOMMANDINFO, DefSubclassProc, IContextMenu, IContextMenu2,
    IContextMenu3, IShellItem, RemoveWindowSubclass, SHCreateItemFromParsingName,
    SetWindowSubclass,
};
use windows::Win32::UI::WindowsAndMessaging::{
    CreatePopupMenu, DestroyMenu, GetCursorPos, HMENU, SW_SHOWNORMAL, TPM_RETURNCMD,
    TPM_RIGHTBUTTON, TrackPopupMenu, WM_DRAWITEM, WM_INITMENUPOPUP, WM_MEASUREITEM, WM_MENUCHAR,
};
use windows::core::{HSTRING, Interface, PCSTR};
use winreg::{RegKey, enums::HKEY_LOCAL_MACHINE};

fn system32() -> PathBuf {
    PathBuf::from(std::env::var_os("SystemRoot").unwrap_or_else(|| r"C:\Windows".into()))
        .join("System32")
}

pub(crate) fn wsl_find(distribution: &str) -> tokio::process::Command {
    let system = system32();
    let mut command = tokio::process::Command::new(system.join("wsl.exe"));
    command
        .current_dir(system)
        .creation_flags(CREATE_NO_WINDOW.0)
        .args([
            "--distribution",
            distribution,
            "--cd",
            "/",
            "--exec",
            "/usr/bin/timeout",
            "-k",
            "1",
            "18",
            "/usr/bin/stdbuf",
            // Flush NUL-delimited matches even if the overall scan times out.
            "-o0",
            "/usr/bin/find",
            "-P",
            "/tmp",
            "/home",
            "/root",
            "/",
            "-xdev",
            "-mindepth",
            "1",
            "(",
            "-path",
            "/home",
            "-o",
            "-path",
            "/root",
            "-o",
            "-path",
            "/tmp",
            ")",
            // Don't walk these starting points twice. Still match their names under /.
            "-prune",
            "-false",
            "-o",
            "(",
            "-path",
            "/proc",
            "-o",
            "-path",
            "/dev",
            "-o",
            "-path",
            "/sys",
            "-o",
            "-path",
            "/run",
            "-o",
            "-path",
            "/mnt",
            "-o",
            "-name",
            ".tools-desktop-recovery",
            ")",
            "-prune",
            "-o",
            "(",
            "-type",
            "f",
            "-o",
            "-type",
            "d",
            ")",
        ]);
    command
}

fn terminal(path: &Path, shell: ShellKind) -> AppResult<Command> {
    let system = system32();
    let mut command = match shell {
        ShellKind::Cmd => {
            let mut cmd = Command::new(system.join("cmd.exe"));
            cmd.args(["/d", "/v:off"]);
            if wsl_distribution_for_path(path).is_some() {
                // Cmd rejects UNC working directories. Keep the command fixed and
                // pass the validated directory through a quoted environment variable.
                if path.to_string_lossy().contains(['"', '\r', '\n']) {
                    return Err(AppErrorDto::new(
                        "file.terminal_path",
                        "此路径不能用于命令提示符",
                    ));
                }
                cmd.current_dir(&system)
                    .env("TOOLBOX_FOLDER", path)
                    .arg("/k")
                    .raw_arg(r#"pushd "%TOOLBOX_FOLDER%""#);
            } else {
                cmd.current_dir(path);
            }
            cmd
        }
        ShellKind::WindowsPowerShell => {
            let mut ps = Command::new(system.join(r"WindowsPowerShell\v1.0\powershell.exe"));
            ps.args(["-NoLogo", "-NoProfile"]);
            if wsl_distribution_for_path(path).is_some() {
                ps.current_dir(&system).env("TOOLBOX_FOLDER", path).args([
                    "-NoExit",
                    "-Command",
                    "Set-Location -LiteralPath $env:TOOLBOX_FOLDER; Remove-Item Env:TOOLBOX_FOLDER",
                ]);
            } else {
                ps.current_dir(path);
            }
            ps
        }
        ShellKind::WslDefault => {
            let mut wsl = Command::new(system.join("wsl.exe"));
            wsl.current_dir(&system);
            if let Some(name) = wsl_distribution_for_path(path) {
                wsl.arg("--distribution").arg(name);
            }
            wsl.arg("--cd").arg(to_wsl_path(&path.to_string_lossy())?);
            wsl
        }
        _ => return Err(AppErrorDto::new("file.shell_invalid", "不支持该终端类型")),
    };
    // These are independent interactive consoles explicitly opened by the user.
    command.creation_flags(CREATE_NEW_CONSOLE.0);
    Ok(command)
}

// A GUI host can have closed or redirected standard handles. WSL reads EOF and
// exits immediately when those are inherited. Request fresh console handles.
fn launch_wsl_console(command: &Command, hidden_probe: bool) -> AppResult<()> {
    use windows::Win32::Foundation::{CloseHandle, WAIT_OBJECT_0};
    use windows::Win32::System::Threading::{
        CreateProcessW, GetExitCodeProcess, PROCESS_INFORMATION, STARTF_USESHOWWINDOW,
        STARTUPINFOW, WaitForSingleObject,
    };
    use windows::core::PWSTR;
    let exe = HSTRING::from(command.get_program());
    let cwd = HSTRING::from(system32().as_os_str());
    let mut line = String::from("wsl.exe");
    for arg in command.get_args() {
        let value = arg.to_string_lossy();
        if value.contains(['"', '\0', '\r', '\n']) || value.ends_with('\\') {
            return Err(AppErrorDto::new("file.terminal_path", "WSL 启动路径无效"));
        }
        // wsl.exe parses its own option tokens before splitting the Linux argv.
        // Quoting --distribution or --cd turns the flag into a shell command.
        line.push(' ');
        if value.contains(char::is_whitespace) {
            line.push('"');
            line.push_str(&value);
            line.push('"');
        } else {
            line.push_str(&value);
        }
    }
    let mut wide = line.encode_utf16().chain([0]).collect::<Vec<_>>();
    let mut startup = STARTUPINFOW {
        cb: size_of::<STARTUPINFOW>() as u32,
        ..Default::default()
    };
    if hidden_probe {
        startup.dwFlags = STARTF_USESHOWWINDOW;
    }
    let mut process = PROCESS_INFORMATION::default();
    // SAFETY: executable and cwd are fixed system paths, the writable argv buffer
    // is NUL terminated, and both returned handles are closed on every success path.
    unsafe {
        CreateProcessW(
            &exe,
            Some(PWSTR(wide.as_mut_ptr())),
            None,
            None,
            false,
            CREATE_NEW_CONSOLE,
            None,
            &cwd,
            &startup,
            &mut process,
        )
        .map_err(|_| {
            AppErrorDto::new("file.open_terminal", "无法启动 WSL，请检查发行版和终端安装")
        })?;
        let _ = CloseHandle(process.hThread);
        let wait = WaitForSingleObject(process.hProcess, if hidden_probe { 10000 } else { 350 });
        let mut code = 0;
        let failed = wait == WAIT_OBJECT_0
            && (GetExitCodeProcess(process.hProcess, &mut code).is_err()
                || code != 0
                || !hidden_probe);
        let _ = CloseHandle(process.hProcess);
        if failed || (hidden_probe && wait != WAIT_OBJECT_0) {
            return Err(AppErrorDto::new(
                "file.wsl_terminal_exited",
                "WSL 启动后已退出，请检查发行版、默认 Shell 和目录权限",
            ));
        }
    }
    Ok(())
}

pub(crate) fn open_terminal(path: &Path, shell: ShellKind) -> AppResult<()> {
    let mut command = terminal(path, shell)?;
    if shell == ShellKind::WslDefault {
        return launch_wsl_console(&command, false);
    }
    command
        .spawn()
        .app_error("file.open_terminal", "未能打开终端，请检查终端是否已安装")?;
    Ok(())
}

fn rar_executable() -> AppResult<PathBuf> {
    let registered = RegKey::predef(HKEY_LOCAL_MACHINE)
        .open_subkey(r"SOFTWARE\Microsoft\Windows\CurrentVersion\App Paths\WinRAR.exe")
        .ok()
        .and_then(|key| key.get_value::<String, _>("").ok())
        .map(|s| PathBuf::from(s.trim_matches('"')).with_file_name("Rar.exe"));
    let standard =
        std::env::var_os("ProgramFiles").map(|p| PathBuf::from(p).join(r"WinRAR\Rar.exe"));
    registered
        .into_iter()
        .chain(standard)
        .find(|p| p.is_absolute() && !p.to_string_lossy().starts_with(r"\\") && p.is_file())
        .ok_or_else(|| {
            AppErrorDto::new(
                "file.rar_unavailable",
                "未找到 WinRAR 的 Rar.exe，请安装 WinRAR 或选择 ZIP、TAR",
            )
        })
}

pub(crate) fn archive(path: &Path, format: FileArchiveFormat, op: &Operation) -> AppResult<()> {
    let ext = match format {
        FileArchiveFormat::Zip => "zip",
        FileArchiveFormat::Rar => "rar",
        FileArchiveFormat::Tar => "tar",
    };
    let parent = path
        .parent()
        .ok_or_else(|| AppErrorDto::new("file.invalid_parent", "没有可用的父目录"))?;
    let name = path
        .file_name()
        .ok_or_else(|| AppErrorDto::new("file.invalid_name", "无效的文件夹名称"))?;
    let mut output_name = name.to_os_string();
    output_name.push(format!(".{ext}"));
    let target = parent.join(output_name);
    if target
        .try_exists()
        .app_error("file.archive_access", "无法读取压缩目标")?
    {
        return Err(AppErrorDto::new(
            "file.conflict",
            "同名压缩包已存在，请先重命名",
        ));
    }
    let staging = tempfile::Builder::new()
        .prefix(".toolbox-archive-")
        .tempdir_in(parent)
        .app_error("file.archive_access", "无法在上级目录创建压缩包")?;
    let archive = staging.path().join(format!("output.{ext}"));
    let mut command = if ext == "rar" {
        let mut rar = Command::new(rar_executable()?);
        rar.args(["a", "-cfg-", "-idq", "-o-", "-ep1", "--"])
            .arg(&archive);
        rar
    } else {
        let mut tar = Command::new(system32().join("tar.exe"));
        tar.args(["-a", "-cf"]).arg(&archive).arg("--");
        tar
    };
    op.check()?;
    // Pass a relative source after --, never an option or @list file. The
    // output is a fresh sibling, so no partial archive is ever published.
    command.current_dir(parent).arg(Path::new(".").join(name));
    run_archive_tool(&mut command, op)?;
    tempfile::TempPath::from_path(archive)
        .persist_noclobber(target)
        .map_err(|_| {
            AppErrorDto::new(
                "file.archive_save",
                "无法保存压缩包，请确认目标可写且没有同名文件",
            )
        })?;
    Ok(())
}

fn run_archive_tool(command: &mut Command, op: &Operation) -> AppResult<()> {
    let mut child = command
        .env_remove("RAR")
        .env_remove("TAR_OPTIONS")
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .creation_flags(CREATE_NO_WINDOW.0)
        .spawn()
        .app_error(
            "file.archive_tool",
            "无法启动归档程序，请检查 Windows tar 或 WinRAR",
        )?;
    loop {
        let status = op.check().and_then(|()| {
            child
                .try_wait()
                .app_error("file.archive_wait", "无法获取压缩进度")
        });
        match status {
            Ok(Some(exit)) if exit.success() => break,
            Ok(Some(_)) => {
                return Err(AppErrorDto::new(
                    "file.archive_failed",
                    "归档操作失败，请检查格式、加密状态、权限和磁盘空间",
                ));
            }
            Ok(None) => std::thread::sleep(Duration::from_millis(100)),
            Err(error) => {
                let _ = child.kill();
                let _ = child.wait();
                return Err(error);
            }
        }
    }
    op.check()
}

pub(crate) fn extract(path: &Path, target: &Path, op: &Operation) -> AppResult<()> {
    let parent = target
        .parent()
        .ok_or_else(|| AppErrorDto::new("file.invalid_parent", "没有可用的父目录"))?;
    let staging = tempfile::Builder::new()
        .prefix(".toolbox-extract-")
        .tempdir_in(parent)
        .app_error("file.archive_access", "无法创建解压目录")?;
    // Keep bsdtar's default traversal and symlink protections. Never enable -P.
    let mut command = Command::new(system32().join("tar.exe"));
    command
        .current_dir(staging.path())
        .args(["--no-same-owner", "--no-same-permissions", "-k", "-xf"])
        .arg(path);
    run_archive_tool(&mut command, op)?;
    verify_extracted(staging.path(), op)?;
    op.check()?;
    // Windows rename refuses to replace an existing directory.
    std::fs::rename(staging.path(), target).app_error(
        "file.extract_save",
        "无法保存解压目录，请检查权限或同名项目",
    )
}

fn verify_extracted(root: &Path, op: &Operation) -> AppResult<()> {
    use std::os::windows::fs::MetadataExt;
    let mut stack =
        vec![std::fs::read_dir(root).app_error("file.extract_read", "无法检查解压目录")?];
    while let Some(entries) = stack.last_mut() {
        op.check()?;
        let Some(entry) = entries.next() else {
            stack.pop();
            continue;
        };
        let entry = entry.app_error("file.extract_read", "无法检查解压条目")?;
        let metadata = entry
            .metadata()
            .app_error("file.extract_read", "无法检查解压条目")?;
        if metadata.file_attributes()
            & windows::Win32::Storage::FileSystem::FILE_ATTRIBUTE_REPARSE_POINT.0
            != 0
        {
            return Err(AppErrorDto::new(
                "file.extract_link",
                "压缩包包含链接，已取消解压",
            ));
        }
        if metadata.is_dir() {
            stack.push(
                std::fs::read_dir(entry.path())
                    .app_error("file.extract_read", "无法检查解压目录")?,
            );
        }
    }
    Ok(())
}

struct ShellMenu {
    context: IContextMenu,
    handle: HMENU,
}

impl Drop for ShellMenu {
    fn drop(&mut self) {
        // SAFETY: CreatePopupMenu transferred exclusive ownership to this object.
        unsafe {
            let _ = DestroyMenu(self.handle);
        }
    }
}

thread_local! {
    static ACTIVE_MENU:RefCell<Option<IContextMenu>>=const{RefCell::new(None)};
}

// Shell extensions may lazily populate submenus and draw their own items.
// Only forward messages for the synchronous lifetime of TrackPopupMenu.
unsafe extern "system" fn menu_messages(
    hwnd: HWND,
    msg: u32,
    w: WPARAM,
    l: LPARAM,
    _id: usize,
    _data: usize,
) -> LRESULT {
    if matches!(
        msg,
        WM_INITMENUPOPUP | WM_DRAWITEM | WM_MEASUREITEM | WM_MENUCHAR
    ) && let Some(menu) = ACTIVE_MENU.with(|active| active.borrow().clone())
    {
        // SAFETY: messages originate from the owning UI thread; COM references
        // are cloned before invoking extensions that can re-enter the window.
        unsafe {
            if let Ok(handler) = menu.cast::<IContextMenu3>() {
                let mut result = LRESULT::default();
                if handler.HandleMenuMsg2(msg, w, l, Some(&mut result)).is_ok() {
                    return result;
                }
            } else if msg != WM_MENUCHAR
                && let Ok(handler) = menu.cast::<IContextMenu2>()
                && handler.HandleMenuMsg(msg, w, l).is_ok()
            {
                return LRESULT(0);
            }
        }
    }
    // SAFETY: forward the unmodified message to the next window procedure.
    unsafe { DefSubclassProc(hwnd, msg, w, l) }
}

impl ShellMenu {
    fn new(path: &Path) -> windows::core::Result<Self> {
        // SAFETY: the Shell is initialized on the calling STA. All returned
        // interfaces and the popup live on that same thread.
        unsafe {
            let item: IShellItem =
                SHCreateItemFromParsingName(&HSTRING::from(path.as_os_str()), None)?;
            let context: IContextMenu = item.BindToHandler(None, &BHID_SFUIObject)?;
            let menu = Self {
                context,
                handle: CreatePopupMenu()?,
            };
            menu.context
                .QueryContextMenu(menu.handle, 0, 1, 0x7fff, CMF_NORMAL)
                .ok()?;
            Ok(menu)
        }
    }

    fn track(&self, hwnd: HWND) -> windows::core::Result<bool> {
        // SAFETY: the owning Tauri window and callbacks are used only on the UI
        // thread. Only an id selected by the native menu can invoke a Shell verb.
        unsafe {
            let mut point = POINT::default();
            GetCursorPos(&mut point)?;
            SetWindowSubclass(hwnd, Some(menu_messages), 1, 0).ok()?;
            ACTIVE_MENU.with(|active| active.replace(Some(self.context.clone())));
            let id = TrackPopupMenu(
                self.handle,
                TPM_RETURNCMD | TPM_RIGHTBUTTON,
                point.x,
                point.y,
                None,
                hwnd,
                None,
            )
            .0;
            ACTIVE_MENU.with(|active| active.take());
            let _ = RemoveWindowSubclass(hwnd, Some(menu_messages), 1);
            if !(1..=0x7fff).contains(&id) {
                return Ok(false);
            }
            let invocation = CMINVOKECOMMANDINFO {
                cbSize: size_of::<CMINVOKECOMMANDINFO>() as u32,
                hwnd,
                lpVerb: PCSTR((id - 1) as usize as *const u8),
                nShow: SW_SHOWNORMAL.0,
                ..Default::default()
            };
            self.context.InvokeCommand(&invocation)?;
            Ok(true)
        }
    }
}

pub(crate) async fn show_menu<R: tauri::Runtime>(
    window: tauri::Window<R>,
    path: PathBuf,
) -> AppResult<bool> {
    static SLOT: tokio::sync::Semaphore = tokio::sync::Semaphore::const_new(1);
    let permit = SLOT
        .try_acquire()
        .map_err(|_| AppErrorDto::new("file.menu_busy", "系统菜单已打开"))?;
    let unavailable = || AppErrorDto::new("file.system_menu", "无法打开 Windows 右键菜单");
    let (send, receive) = tokio::sync::oneshot::channel();
    let owner = window.clone();
    window
        .run_on_main_thread(move || {
            let _permit = permit;
            let result = owner.hwnd().map_err(|_| unavailable()).and_then(|handle| {
                ShellMenu::new(&path)
                    .and_then(|menu| menu.track(HWND(handle.0)))
                    .map_err(|_| unavailable())
            });
            let _ = send.send(result);
        })
        .map_err(|_| unavailable())?;
    receive.await.map_err(|_| unavailable())?
}

#[cfg(test)]
mod tests {
    use super::*;
    use windows::Win32::System::Com::{COINIT_APARTMENTTHREADED, CoInitializeEx, CoUninitialize};
    use windows::Win32::UI::WindowsAndMessaging::GetMenuItemCount;

    #[test]
    #[ignore = "reads the Windows Shell context menu without displaying it or invoking a verb"]
    fn file_menu_native_system() {
        let dir = tempfile::tempdir_in(std::env::var("TOOLBOX_VIEWS_ROOT").unwrap()).unwrap();
        let file = dir.path().join("demo.txt");
        std::fs::write(&file, "test").unwrap();
        // SAFETY: the COM apartment and all test-owned menus live on this thread.
        unsafe {
            CoInitializeEx(None, COINIT_APARTMENTTHREADED).ok().unwrap();
            for path in [dir.path(), &file] {
                let menu = ShellMenu::new(path).unwrap();
                let count = GetMenuItemCount(Some(menu.handle));
                eprintln!("native menu items: {count}");
                assert!(count > 0);
            }
            CoUninitialize();
        }
    }

    #[test]
    #[ignore = "uses a hidden fresh console and a running WSL distribution"]
    fn file_menu_wsl_console_probe() {
        let name = std::env::var("TOOLBOX_TEST_RUNNING_DISTRO").unwrap();
        let fixture = tempfile::Builder::new()
            .prefix("选择 & test-")
            .tempdir_in(format!(r"\\wsl.localhost\{name}\tmp"))
            .unwrap();
        let disk = tempfile::tempdir_in(r"D:\DeveloperToolbox").unwrap();
        for path in [fixture.path(), disk.path()] {
            let marker = uuid::Uuid::new_v4().to_string();
            std::fs::write(path.join(&marker), b"").unwrap();
            let mut cmd = terminal(path, ShellKind::WslDefault).unwrap();
            cmd.args([
                "--exec",
                "/bin/sh",
                "-c",
                "test -t 0 && test -t 1 && test -f $1",
                "verify-cwd",
                &marker,
            ]);
            launch_wsl_console(&cmd, true).unwrap();
        }
    }

    #[test]
    fn file_menu_terminal_targets() {
        let path = Path::new(r"D:\数据 & 文件");
        for shell in [ShellKind::Cmd, ShellKind::WindowsPowerShell] {
            assert_eq!(terminal(path, shell).unwrap().get_current_dir(), Some(path));
        }
        assert!(terminal(path, ShellKind::Bash).is_err());
        let command = terminal(
            Path::new(r"\\wsl.localhost\Ubuntu-22.04\home\测试"),
            ShellKind::WslDefault,
        )
        .unwrap();
        assert_eq!(
            command.get_args().collect::<Vec<_>>(),
            vec!["--distribution", "Ubuntu-22.04", "--cd", "/home/测试"]
        );
        let command = terminal(path, ShellKind::WslDefault).unwrap();
        assert_eq!(
            command.get_args().collect::<Vec<_>>(),
            vec!["--cd", "/mnt/d/数据 & 文件"]
        );
    }
}
