use std::{
    fs::{self, OpenOptions},
    io::{self, Read, Write},
    os::windows::{ffi::OsStringExt, fs::OpenOptionsExt, io::AsRawHandle},
    path::{Path, PathBuf},
    process::{self, Stdio},
    time::Duration,
};

use serde::{Deserialize, Serialize};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio_util::sync::CancellationToken;
use uuid::Uuid;
use windows::{
    Win32::{
        Foundation::{CloseHandle, HANDLE, WAIT_OBJECT_0},
        Storage::FileSystem::FILE_SHARE_READ,
        System::Threading::{
            GetCurrentProcess, OpenProcess, PROCESS_NAME_WIN32, PROCESS_QUERY_LIMITED_INFORMATION,
            PROCESS_SYNCHRONIZE, QueryFullProcessImageNameW, WaitForSingleObject,
        },
        UI::{
            Shell::FOLDERID_RoamingAppData,
            WindowsAndMessaging::{MB_ICONERROR, MB_OK, MessageBoxW},
        },
    },
    core::{PWSTR, w},
};

use crate::{
    error::{AppErrorDto, AppResult},
    infrastructure::{
        cloud_document_files::{atomic_json, ensure_safe_path},
        database::Persistence,
        desktop_profile::{DesktopProfile, headless_validation_root},
        platform::windows::{
            creation_time, file_manager::known_folder, installer_bundle_id, installer_product_name,
            installer_product_version,
        },
    },
};

const HELPER: &str = "Aier-UpdateHandoff.exe";
const JOBS: &str = "update-jobs";
const ACK_TIMEOUT: Duration = Duration::from_secs(15);
const EXIT_TIMEOUT_MS: u32 = 30_000;
const INSTALL_TIMEOUT_MS: u32 = 10 * 60_000;
const JOB_BYTES: u64 = 32 * 1024;

pub(crate) struct VerifiedInstaller {
    pub id: Uuid,
    pub path: PathBuf,
    pub version: String,
    pub signature: String,
    pub _stage: tempfile::TempDir,
}

#[derive(Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct Job {
    id: Uuid,
    parent_pid: u32,
    parent_created: u64,
    previous_version: String,
    target_version: String,
    signature: String,
}

pub(crate) async fn launch(
    profile: PathBuf,
    installer: VerifiedInstaller,
    product: String,
    registry: String,
    previous_version: String,
    public_key: String,
) -> AppResult<()> {
    let database = profile.join("tools-desktop.sqlite3");
    ensure_safe_path(&database)?;
    let id = installer.id;
    // All application Repository pools have already closed. Keep the profile lease
    // through the snapshot and release it only when this process exits.
    Persistence::create_stopped_update_backup(&database, id).await?;
    let (dir, job) = tokio::task::spawn_blocking(move || {
        prepare(
            &profile,
            installer,
            &product,
            &registry,
            previous_version,
            &public_key,
        )
    })
    .await
    .map_err(|_| handoff_error("update.handoff_prepare"))??;
    let mut child = tokio::process::Command::new(dir.join(HELPER))
        .arg("--aier-update-handoff")
        .current_dir(&dir)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .map_err(|_| handoff_error("update.handoff_spawn"))?;
    let exchange = async {
        let mut input = child
            .stdin
            .take()
            .ok_or_else(|| handoff_error("update.handoff_pipe"))?;
        let mut output = child
            .stdout
            .take()
            .ok_or_else(|| handoff_error("update.handoff_pipe"))?;
        let bytes = serde_json::to_vec(&job).map_err(|_| handoff_error("update.handoff_pipe"))?;
        input
            .write_all(&bytes)
            .await
            .map_err(|_| handoff_error("update.handoff_pipe"))?;
        input
            .shutdown()
            .await
            .map_err(|_| handoff_error("update.handoff_pipe"))?;
        drop(input);
        if output.read_u8().await.ok() == Some(1) {
            Ok(())
        } else {
            Err(handoff_error("update.handoff_rejected"))
        }
    };
    match tokio::time::timeout(ACK_TIMEOUT, exchange).await {
        Ok(Ok(())) => Ok(()),
        failure => {
            // At this point the helper cannot install while its parent is alive.
            // Reap this owned process before the fallback shutdown proceeds.
            if child.try_wait().ok().flatten().is_none() {
                let _ = child.kill().await;
            }
            let _ = child.wait().await;
            match failure {
                Ok(Err(error)) => Err(error),
                _ => Err(handoff_error("update.handoff_timeout")),
            }
        }
    }
}

fn prepare(
    profile: &Path,
    installer: VerifiedInstaller,
    product: &str,
    registry: &str,
    previous_version: String,
    public_key: &str,
) -> AppResult<(PathBuf, Job)> {
    let job_dir = profile.join(JOBS).join(installer.id.to_string());
    for path in [&job_dir, &installer.path] {
        ensure_safe_path(path)?;
    }
    let current = local_path(
        &std::env::current_exe().map_err(|_| handoff_error("update.installation_unknown"))?,
    );
    require_current_installation(registry, &current)?;
    if super::stable_version(&installer.version).as_deref() != Some(installer.version.as_str())
        || !higher(&installer.version, &previous_version)
    {
        return Err(handoff_error("update.installer_version_invalid"));
    }
    fs::create_dir_all(profile.join(JOBS)).map_err(|_| handoff_error("update.handoff_prepare"))?;
    let stage = tempfile::Builder::new()
        .prefix(".preparing-update-")
        .tempdir_in(profile.join(JOBS))
        .map_err(|_| handoff_error("update.handoff_prepare"))?;
    let staged = stage.path().join(super::setup_name(&installer.version));
    copy_new(&installer.path, &staged)?;
    verify_package(
        &staged,
        product,
        registry,
        public_key,
        &installer.signature,
        &installer.version,
    )?;
    copy_new(&current, &stage.path().join(HELPER))?;
    let job = Job {
        id: installer.id,
        parent_pid: process::id(),
        // SAFETY: this pseudo handle belongs to our process and is not closed.
        parent_created: creation_time(unsafe { GetCurrentProcess() })
            .ok_or_else(|| handoff_error("update.parent_identity"))?,
        previous_version,
        target_version: installer.version,
        signature: installer.signature,
    };
    record(stage.path(), &job, "prepared", None)?;
    if !matches!(fs::symlink_metadata(&job_dir), Err(error) if error.kind() == io::ErrorKind::NotFound)
    {
        return Err(handoff_error("update.handoff_already_prepared"));
    }
    fs::rename(stage.path(), &job_dir).map_err(|_| handoff_error("update.handoff_prepare"))?;
    Ok((job_dir, job))
}

pub(crate) fn run(config: &tauri::Config, version: &str) -> i32 {
    let Some(field) = config.product_name.as_deref() else {
        return 1;
    };
    let Some(public_key) = super::update_public_key(config) else {
        return 1;
    };
    let Ok(profile) = configured_profile(config) else {
        return 1;
    };
    let mut input = Vec::new();
    if io::stdin()
        .take(JOB_BYTES + 1)
        .read_to_end(&mut input)
        .is_err()
        || input.len() as u64 > JOB_BYTES
    {
        return 1;
    }
    let Ok(job) = serde_json::from_slice::<Job>(&input) else {
        return 1;
    };
    let job_dir = profile.join(JOBS).join(job.id.to_string());
    let self_path = match std::env::current_exe() {
        Ok(path) => path,
        Err(_) => return 1,
    };
    if !safe_same_path(&job_dir.join(HELPER), &self_path)
        || job.previous_version != version
        || super::stable_version(&job.target_version).as_deref()
            != Some(job.target_version.as_str())
        || !higher(&job.target_version, &job.previous_version)
    {
        return 1;
    }

    let mut acknowledged = false;
    if let Err(error) = run_job(
        &profile,
        &job_dir,
        &job,
        field,
        install_registry_name(config),
        public_key,
        &mut acknowledged,
    ) {
        let _ = record(&job_dir, &job, "stopped", Some(&error.code));
        if acknowledged {
            report_cli_failure();
        }
        return 1;
    }
    0
}

fn run_job(
    profile: &Path,
    job_dir: &Path,
    job: &Job,
    product: &str,
    registry: &str,
    public_key: &str,
    acknowledged: &mut bool,
) -> AppResult<()> {
    let installed = registered_executable(registry)?;
    let parent = parent_handle(job, &installed)?;
    let package = job_dir.join(super::setup_name(&job.target_version));
    ensure_safe_path(&package)?;
    // Deny write and delete access to the staged image from verification through CreateProcess.
    let locked_package = OpenOptions::new()
        .read(true)
        .share_mode(FILE_SHARE_READ.0)
        .open(&package)
        .map_err(|_| handoff_error("update.installer_unavailable"))?;
    verify_package(
        &package,
        product,
        registry,
        public_key,
        &job.signature,
        &job.target_version,
    )?;
    record(job_dir, job, "waiting_for_exit", None)?;
    io::stdout()
        .write_all(&[1])
        .and_then(|()| io::stdout().flush())
        .map_err(|_| handoff_error("update.handoff_pipe"))?;
    *acknowledged = true;
    // SAFETY: the verified parent process handle remains valid during the wait.
    if unsafe { WaitForSingleObject(parent.0, EXIT_TIMEOUT_MS) } != WAIT_OBJECT_0 {
        return Err(handoff_error("update.parent_exit_timeout"));
    }
    let lease = DesktopProfile::open(profile)?;
    Persistence::verify_update_backup(profile, job.id)?;
    require_current_installation(registry, &installed)?;
    record(job_dir, job, "installer_starting", None)?;
    let mut installer = process::Command::new(&package)
        .args(["/P", "/UPDATE", "/NS"])
        .current_dir(job_dir)
        .spawn()
        .map_err(|_| handoff_error("update.installer_start_failed"))?;
    drop(locked_package);
    // SAFETY: Child owns the Windows process handle until after we read the status.
    if unsafe { WaitForSingleObject(HANDLE(installer.as_raw_handle()), INSTALL_TIMEOUT_MS) }
        != WAIT_OBJECT_0
    {
        // NSIS owns the partially written installation. The helper does not kill it or retry it.
        return Err(handoff_error("update.installer_result_unknown"));
    }
    let status = installer
        .wait()
        .map_err(|_| handoff_error("update.installer_result_unknown"))?;
    if !status.success() {
        return Err(handoff_error("update.installer_failed"));
    }
    require_current_installation(registry, &installed)?;
    if installer_product_version(&installed).as_deref() != Some(job.target_version.as_str()) {
        return Err(handoff_error("update.installed_version_mismatch"));
    }
    record(job_dir, job, "installer_completed", None)?;
    drop(lease);
    process::Command::new(&installed)
        .current_dir(
            installed
                .parent()
                .ok_or_else(|| handoff_error("update.installation_unknown"))?,
        )
        .spawn()
        .map_err(|_| handoff_error("update.restart_failed"))?;
    Ok(())
}

fn configured_profile(config: &tauri::Config) -> AppResult<PathBuf> {
    if let Some(root) = headless_validation_root(config) {
        return Ok(root);
    }
    known_folder(&FOLDERID_RoamingAppData)
        .map(|path| path.join(&config.identifier))
        .ok_or_else(|| handoff_error("storage.profile_path"))
}

pub(crate) fn install_registry_name(config: &tauri::Config) -> &str {
    if config.identifier == "com.toolsdesktop.app.validation" {
        &config.identifier
    } else {
        config.product_name.as_deref().unwrap_or("Aier")
    }
}

fn registered_executable(product: &str) -> AppResult<PathBuf> {
    use winreg::{RegKey, enums::HKEY_CURRENT_USER};
    let registry_path = format!(r"Software\Microsoft\Windows\CurrentVersion\Uninstall\{product}");
    let key = RegKey::predef(HKEY_CURRENT_USER)
        .open_subkey(registry_path)
        .map_err(|_| handoff_error("update.installation_unknown"))?;
    let directory: String = key
        .get_value("InstallLocation")
        .map_err(|_| handoff_error("update.installation_unknown"))?;
    let installed = PathBuf::from(directory.trim_matches('"')).join("Aier.exe");
    ensure_safe_path(&installed)?;
    if !installed.is_file() {
        return Err(handoff_error("update.installation_unknown"));
    }
    Ok(installed)
}

fn require_current_installation(product: &str, expected: &Path) -> AppResult<()> {
    if safe_same_path(expected, &registered_executable(product)?) {
        Ok(())
    } else {
        Err(handoff_error("update.installation_changed"))
    }
}

fn safe_same_path(first: &Path, second: &Path) -> bool {
    let first = local_path(first);
    let second = local_path(second);
    ensure_safe_path(&first).is_ok()
        && ensure_safe_path(&second).is_ok()
        && matches!((fs::canonicalize(first), fs::canonicalize(second)), (Ok(first), Ok(second)) if first == second)
}

fn local_path(path: &Path) -> PathBuf {
    use std::path::{Component, Prefix};
    let mut components = path.components();
    if let Some(Component::Prefix(prefix)) = components.next()
        && let Prefix::VerbatimDisk(drive) = prefix.kind()
        && components.next() == Some(Component::RootDir)
    {
        let mut ordinary = PathBuf::from(format!("{}:\\", char::from(drive)));
        for part in components {
            if let Component::Normal(name) = part {
                ordinary.push(name);
            } else {
                return path.to_owned();
            }
        }
        ordinary
    } else {
        path.to_owned()
    }
}

struct OwnedProcess(HANDLE);

impl Drop for OwnedProcess {
    fn drop(&mut self) {
        // SAFETY: the struct owns this handle from OpenProcess.
        let _ = unsafe { CloseHandle(self.0) };
    }
}

fn parent_handle(job: &Job, installed: &Path) -> AppResult<OwnedProcess> {
    // SAFETY: request only a read-only identity query and termination notification.
    let parent = OwnedProcess(
        unsafe {
            OpenProcess(
                PROCESS_QUERY_LIMITED_INFORMATION | PROCESS_SYNCHRONIZE,
                false,
                job.parent_pid,
            )
        }
        .map_err(|_| handoff_error("update.parent_identity"))?,
    );
    if creation_time(parent.0) != Some(job.parent_created) {
        return Err(handoff_error("update.parent_identity"));
    }
    let mut name = vec![0u16; 32_768];
    let mut length = name.len() as u32;
    // SAFETY: the buffer is writable for the declared number of UTF-16 code units.
    unsafe {
        QueryFullProcessImageNameW(
            parent.0,
            PROCESS_NAME_WIN32,
            PWSTR(name.as_mut_ptr()),
            &mut length,
        )
    }
    .map_err(|_| handoff_error("update.parent_identity"))?;
    let image = PathBuf::from(std::ffi::OsString::from_wide(&name[..length as usize]));
    if !safe_same_path(&image, installed) {
        return Err(handoff_error("update.parent_identity"));
    }
    Ok(parent)
}

fn verify_package(
    path: &Path,
    product: &str,
    registry: &str,
    key: &str,
    signature: &str,
    version: &str,
) -> AppResult<()> {
    super::private_github::verify_installer(
        path,
        key,
        signature,
        version,
        &CancellationToken::new(),
    )
    .map_err(handoff_error)?;
    let identifier = if registry == "com.toolsdesktop.app.validation" {
        registry
    } else {
        "com.toolsdesktop.app"
    };
    verify_package_identity(path, product, identifier)
}

pub(super) fn verify_package_identity(
    path: &Path,
    product: &str,
    identifier: &str,
) -> AppResult<()> {
    if installer_product_name(path).as_deref() != Some(product)
        || installer_bundle_id(path).as_deref() != Some(identifier)
    {
        return Err(handoff_error("update.installer_product_invalid"));
    }
    Ok(())
}

fn copy_new(source: &Path, target: &Path) -> AppResult<()> {
    ensure_safe_path(source)?;
    ensure_safe_path(target)?;
    let mut input = fs::File::open(source).map_err(|_| handoff_error("update.handoff_prepare"))?;
    let mut output =
        fs::File::create_new(target).map_err(|_| handoff_error("update.handoff_prepare"))?;
    io::copy(&mut input, &mut output)
        .and_then(|_| output.sync_all())
        .map_err(|_| handoff_error("update.handoff_prepare"))
}

fn record(dir: &Path, job: &Job, phase: &str, code: Option<&str>) -> AppResult<()> {
    atomic_json(
        &dir.join("status.json"),
        &serde_json::json!({
            "schemaVersion": 1, "operationId": job.id, "previousVersion": job.previous_version,
            "targetVersion": job.target_version, "phase": phase, "errorCode": code,
            "timestampUtc": chrono::Utc::now(),
        }),
    )
    .map_err(|_| handoff_error("update.handoff_receipt"))
}

fn higher(target: &str, current: &str) -> bool {
    fn numbers(version: &str) -> Option<Vec<u64>> {
        let version = super::stable_version(version)?;
        version.split('.').map(|part| part.parse().ok()).collect()
    }
    matches!((numbers(target), numbers(current)), (Some(target), Some(current)) if target > current)
}

pub(crate) fn handoff_error(code: &str) -> AppErrorDto {
    let message = match code {
        "update.installer_product_invalid" => "安装包的应用名称或更新通道与当前安装不一致。",
        "update.installer_unavailable" => "无法读取已验证的安装包，请重新检查更新。",
        "update.close_request_failed" => "无法请求 Aier 安全退出，请重试。",
        _ => "自动安装未能完成。已保留本地数据，可重新打开 Aier 查看。",
    };
    AppErrorDto::new(code, message)
}

pub(crate) fn report_cli_failure() {
    // SAFETY: both strings are static and terminated. This helper has no owner window.
    unsafe {
        MessageBoxW(
            None,
            w!("自动更新未完成。请保留安装包和恢复点，再从开始菜单打开Aier。"),
            w!("Aier更新"),
            MB_OK | MB_ICONERROR,
        );
    }
}
