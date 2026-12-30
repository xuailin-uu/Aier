use super::{AppErrorDto, AppResult, Directory, File, ProjectRun, WritebackBudget, split};
use crate::{infrastructure::platform::windows::ai_project_files, modules::windows_path};
use std::{
    collections::BTreeMap,
    io::{Seek, Write},
    os::windows::process::CommandExt,
    process::{Command, Stdio},
    time::Duration,
};

#[derive(serde::Serialize)]
struct Created {
    path: String,
    parent: u64,
    inode: u64,
    directory: bool,
}

#[derive(Default)]
pub(super) struct NewEntries(BTreeMap<String, Vec<Created>>);

fn unavailable() -> AppErrorDto {
    AppErrorDto::new(
        "ai.task_writeback_unavailable",
        "无法确认 WSL 新文件归属，请检查发行版的 Python 3、项目路径和目录权限",
    )
}

pub(super) fn inode(file: &File) -> AppResult<u64> {
    ai_project_files::wsl_file_index(file).map_err(|_| unavailable())
}

fn directory_index(dir: &Directory) -> AppResult<u64> {
    inode(dir._ancestors.last().ok_or_else(unavailable)?)
}

impl NewEntries {
    pub(super) fn remember(
        &mut self,
        path: &str,
        parent: &Directory,
        inode: u64,
        directory: bool,
    ) -> AppResult<()> {
        let (mount, relative) = split(path)?;
        self.0.entry(mount.into()).or_default().push(Created {
            path: relative.to_owned(),
            parent: directory_index(parent)?,
            inode,
            directory,
        });
        Ok(())
    }

    pub(super) fn apply(self, project: &ProjectRun, budget: &WritebackBudget) -> AppResult<()> {
        for (mount, entries) in self.0 {
            budget.check()?;
            let root = project.local_root(&mount)?;
            let distro =
                windows_path::wsl_distribution_for_path(&root.path).ok_or_else(unavailable)?;
            let unc = windows_path::normalize_wsl_unc_path(&root.path).ok_or_else(unavailable)?;
            let relative = unc
                .to_str()
                .ok_or_else(unavailable)?
                .split('\\')
                .skip(4)
                .collect::<Vec<_>>()
                .join("/");
            let mut input =
                tempfile::tempfile_in(project.scratch.base()).map_err(|_| unavailable())?;
            serde_json::to_writer(
                &mut input,
                &serde_json::json!({
                    "root":relative,
                    "inode":directory_index(root)?,
                    "entries":entries,
                }),
            )
            .map_err(|_| unavailable())?;
            input
                .flush()
                .and_then(|_| input.rewind())
                .map_err(|_| unavailable())?;
            let system = std::env::var_os("SystemRoot").ok_or_else(unavailable)?;
            let mut process =
                Command::new(std::path::PathBuf::from(system).join("System32/wsl.exe"))
                    .creation_flags(windows::Win32::System::Threading::CREATE_NO_WINDOW.0)
                    .args([
                        "--distribution",
                        &distro,
                        "--cd",
                        "/",
                        "--exec",
                        "/usr/bin/python3",
                        "-I",
                        "-S",
                        "-c",
                        include_str!("ownership.py"),
                    ])
                    .stdin(input)
                    .stdout(Stdio::null())
                    .stderr(Stdio::null())
                    .spawn()
                    .map_err(|_| unavailable())?;
            loop {
                match process.try_wait() {
                    Ok(Some(status)) if status.success() => break,
                    Ok(Some(_)) => return Err(unavailable()),
                    state => {
                        if let Err(error) = state
                            .map_err(|_| unavailable())
                            .and_then(|_| budget.check())
                        {
                            let _ = process.kill();
                            let _ = process.wait();
                            return Err(error);
                        }
                        std::thread::sleep(Duration::from_millis(10));
                    }
                }
            }
        }
        Ok(())
    }
}
