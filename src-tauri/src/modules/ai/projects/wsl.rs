//! WSL shares do not implement TxF. Check the whole baseline before mutation,
//! keep undo records through readback, and never overwrite a competing create.
mod ownership;

use super::super::task_writeback::{Change, Entry};
use super::{Directory, ProjectRun, WritebackBudget, catalog_file, stale_file};
use crate::error::{AppErrorDto, AppResult};
use crate::infrastructure::platform::windows::ai_project_files;
use std::{
    collections::BTreeMap,
    fs::{self, File, OpenOptions},
    io::{self, Seek, Write},
    os::windows::fs::OpenOptionsExt,
    path::{Path, PathBuf},
};
use windows::Win32::Storage::FileSystem::{FILE_FLAG_OPEN_REPARSE_POINT, MoveFileW};

fn split(path: &str) -> AppResult<(&str, &str)> {
    let (mount, name) = path
        .strip_prefix('/')
        .and_then(|s| s.split_once('/'))
        .ok_or_else(stale_file)?;
    super::super::task_shell::validate_path(name)?;
    Ok((mount, name))
}

fn relocate(from: &Path, to: &Path) -> io::Result<()> {
    use windows::core::HSTRING;
    // SAFETY: both UTF-16 buffers live through the call. MoveFileW refuses existing targets.
    unsafe {
        MoveFileW(
            &HSTRING::from(from.as_os_str()),
            &HSTRING::from(to.as_os_str()),
        )
    }?;
    Ok(())
}

enum Undo {
    RemoveNew(PathBuf, Option<u64>, bool),
    MakeDir(PathBuf),
    Move(PathBuf, PathBuf),
    Restore(File, File),
}
impl Undo {
    fn apply(self) -> io::Result<()> {
        match self {
            Self::RemoveNew(path, expected, directory) => {
                let handle = if directory {
                    ai_project_files::pin_directory(&path)?
                } else {
                    ai_project_files::open_marker(&path)?
                };
                if Some(ai_project_files::wsl_file_index(&handle)?) != expected {
                    return Err(io::ErrorKind::InvalidData.into());
                }
                drop(handle);
                if directory {
                    fs::remove_dir(path)
                } else {
                    fs::remove_file(path)
                }
            }
            Self::MakeDir(p) => fs::create_dir(p),
            Self::Move(from, to) => relocate(&from, &to),
            Self::Restore(mut file, mut saved) => {
                saved.rewind()?;
                file.rewind()?;
                let size = io::copy(&mut saved, &mut file)?;
                file.set_len(size)?;
                file.sync_all()
            }
        }
    }
}

fn conflict_at(path: &str, reason: &str) -> AppErrorDto {
    AppErrorDto::new(
        "ai.task_writeback_conflict",
        format!("写回冲突 {path}：{reason}"),
    )
}

fn failed() -> AppErrorDto {
    AppErrorDto::new(
        "ai.task_writeback_unavailable",
        "WSL 项目写入失败，请检查文件权限、占用情况和剩余空间",
    )
}

impl ProjectRun {
    #[cfg(test)]
    pub(super) fn commit_project_files(
        &self,
        changes: &[Change],
        budget: &WritebackBudget,
    ) -> AppResult<()> {
        self.commit_checked(changes, &BTreeMap::new(), budget)
            .map(|_| ())
    }

    pub(super) fn commit_checked(
        &self,
        changes: &[Change],
        parents: &BTreeMap<String, Option<String>>,
        budget: &WritebackBudget,
    ) -> AppResult<BTreeMap<String, String>> {
        let mut local = false;
        let mut wsl = false;
        let resolve = |path: &str| {
            let (mount, name) = split(path)?;
            let root = self.local_root(mount)?;
            Ok::<_, AppErrorDto>(root.path.join(name))
        };
        for c in changes {
            for path in [Some(&c.path), c.moved_from.as_ref(), c.copied_from.as_ref()]
                .into_iter()
                .flatten()
            {
                let (mount, _) = split(path)?;
                if crate::modules::windows_path::wsl_distribution_for_path(
                    &self.local_root(mount)?.path,
                )
                .is_some()
                {
                    wsl = true;
                } else {
                    local = true;
                }
            }
        }
        if !wsl {
            return ai_project_files::commit_project_changes(
                changes,
                |mount| Ok(self.local_root(mount)?.path.as_path()),
                budget,
            );
        }
        if local {
            return Err(AppErrorDto::new(
                "ai.task_writeback_unavailable",
                "Windows 和 WSL 无法共享文件事务，请分批写入两个目录",
            ));
        }
        let verify = |c: &Change, expected: &Option<Entry>| {
            budget.check()?;
            let (mount, name) = split(&c.path)?;
            let actual = self.readback_entry(mount, name, false, budget)?;
            if &actual != expected {
                let describe = |entry: &Option<Entry>| match entry {
                    Some(Entry::Directory) => "目录".to_owned(),
                    Some(Entry::File(hash)) => format!("文件 sha256={hash}"),
                    None => "不存在".to_owned(),
                };
                return Err(conflict_at(
                    &c.path,
                    &format!("预期{}，实际{}", describe(expected), describe(&actual)),
                ));
            }
            Ok(())
        };
        // A native Linux process can rename a directory despite Windows sharing flags.
        for mount in ["project", "external"] {
            if changes
                .iter()
                .any(|c| split(&c.path).is_ok_and(|(m, _)| m == mount))
            {
                let root = self.local_root(mount)?;
                if Directory::open(&root.path)?.identity()? != root.identity()? {
                    return Err(conflict_at(mount, "项目根目录身份已变化"));
                }
            }
        }
        let mut ordered = changes.iter().collect::<Vec<_>>();
        ordered.sort_by_key(|c| c.path.matches('/').count());
        for c in &ordered {
            verify(c, &c.before)?;
        }
        let mut undo = Vec::new();
        let mut created = ownership::NewEntries::default();
        let mut directories = BTreeMap::new();
        let mut originals = std::collections::BTreeMap::new();
        let result = (|| {
            for c in ordered.iter().rev() {
                if c.before.is_none()
                    || matches!(
                        (&c.before, &c.after),
                        (Some(Entry::File(_)), Some(Entry::File(_)))
                    )
                {
                    continue;
                }
                let target = resolve(&c.path)?;
                let _pin = Directory::open(target.parent().ok_or_else(stale_file)?)?;
                verify(c, &c.before)?;
                if c.before == Some(Entry::Directory) {
                    fs::remove_dir(&target).map_err(|e| {
                        conflict_at(&c.path, &format!("预期空目录，删除失败：{:?}", e.kind()))
                    })?;
                    undo.push(Undo::MakeDir(target));
                } else {
                    let root = self.local_root(split(&c.path)?.0)?;
                    let backup = root
                        .path
                        .join(format!(".toolbox-undo-{}", uuid::Uuid::new_v4()));
                    relocate(&target, &backup).map_err(|_| failed())?;
                    undo.push(Undo::Move(backup.clone(), target));
                    let mut saved =
                        crate::infrastructure::platform::windows::ai_project_files::open_marker(
                            &backup,
                        )
                        .map_err(|_| stale_file())?;
                    catalog_file(&saved)?;
                    if Some(Entry::File(budget.digest(&mut saved)?)) != c.before {
                        return Err(conflict_at(&c.path, "移动前后文件摘要不一致"));
                    }
                    originals.insert(c.path.as_str(), backup);
                }
            }
            for c in &ordered {
                let Some(after) = &c.after else { continue };
                budget.check()?;
                let target = resolve(&c.path)?;
                let parent = Directory::open(target.parent().ok_or_else(stale_file)?)?;
                let (parent_path, _) = c.path.rsplit_once('/').ok_or_else(stale_file)?;
                if let Some(expected) = directories
                    .get(parent_path)
                    .or_else(|| parents.get(parent_path).and_then(Option::as_ref))
                    && parent.identity()? != *expected
                {
                    return Err(conflict_at(parent_path, "写入前父目录身份已变化"));
                }
                if *after == Entry::Directory {
                    fs::create_dir(&target).map_err(|e| {
                        conflict_at(
                            &c.path,
                            &format!("预期目录不存在，创建失败：{:?}", e.kind()),
                        )
                    })?;
                    let directory = Directory::open(&target);
                    let index = directory
                        .as_ref()
                        .ok()
                        .and_then(|dir| dir._ancestors.last())
                        .and_then(|handle| ai_project_files::wsl_file_index(handle).ok());
                    undo.push(Undo::RemoveNew(target, index, true));
                    directories.insert(c.path.clone(), directory?.identity()?);
                    created.remember(&c.path, &parent, index.ok_or_else(failed)?, true)?;
                    continue;
                }
                if let Some(source) = &c.moved_from {
                    let backup = originals.get(source.as_str()).ok_or_else(stale_file)?;
                    relocate(backup, &target).map_err(|_| failed())?;
                    undo.push(Undo::Move(target, backup.clone()));
                    continue;
                }
                let mut options = OpenOptions::new();
                options
                    .read(true)
                    .write(true)
                    .share_mode(0)
                    .custom_flags(FILE_FLAG_OPEN_REPARSE_POINT.0);
                let mut file = if let Some(Entry::File(hash)) = &c.before {
                    // Preserve Linux permissions and ownership by editing the verified handle.
                    let mut file = options.open(&target).map_err(|_| failed())?;
                    catalog_file(&file)?;
                    if budget.digest(&mut file)? != *hash {
                        return Err(conflict_at(&c.path, "打开后文件摘要与原始基线不符"));
                    }
                    file.rewind().map_err(|_| failed())?;
                    let mut saved =
                        tempfile::tempfile_in(self.scratch.base()).map_err(|_| failed())?;
                    io::copy(&mut file, &mut saved).map_err(|_| failed())?;
                    file.rewind().map_err(|_| failed())?;
                    undo.push(Undo::Restore(
                        file.try_clone().map_err(|_| failed())?,
                        saved,
                    ));
                    file
                } else {
                    let file = options.create_new(true).open(&target).map_err(|e| {
                        conflict_at(
                            &c.path,
                            &format!("预期文件不存在，独占创建失败：{:?}", e.kind()),
                        )
                    })?;
                    let index = ownership::inode(&file);
                    undo.push(Undo::RemoveNew(
                        target.clone(),
                        index.as_ref().ok().copied(),
                        false,
                    ));
                    created.remember(&c.path, &parent, index?, false)?;
                    file
                };
                let size = if let Some(source) = &c.copied_from {
                    let path = resolve(source)?;
                    let dir = Directory::open(path.parent().ok_or_else(stale_file)?)?;
                    let mut input = dir
                        .open_input(
                            path.file_name()
                                .and_then(|s| s.to_str())
                                .ok_or_else(stale_file)?,
                        )
                        .map_err(|_| failed())?;
                    catalog_file(&input)?;
                    io::copy(&mut input, &mut file).map_err(|_| failed())?
                } else {
                    file.write_all(&c.bytes).map_err(|_| failed())?;
                    c.bytes.len() as u64
                };
                file.set_len(size)
                    .and_then(|_| file.sync_all())
                    .and_then(|_| file.rewind())
                    .map_err(|_| failed())?;
                if Entry::File(budget.digest(&mut file)?) != *after {
                    return Err(conflict_at(&c.path, "写入后文件摘要与候选不符"));
                }
                drop(parent);
            }
            created.apply(self, budget)?;
            for c in &ordered {
                if !matches!(
                    (&c.before, &c.after),
                    (Some(Entry::File(_)), Some(Entry::File(_)))
                ) {
                    verify(c, &c.after)?;
                }
            }
            // Linux can rename a WSL directory despite Windows sharing flags.
            // Check adopted and new ancestors while rollback is still available.
            for (path, identity) in parents
                .iter()
                .filter_map(|(p, id)| id.as_ref().map(|id| (p, id)))
                .chain(&directories)
            {
                budget.check()?;
                if self.parent_identity(path)?.as_ref() != Some(identity) {
                    return Err(conflict_at(path, "读回时父目录身份已变化"));
                }
            }
            budget.check()
        })();
        if let Err(error) = result {
            let mut incomplete = false;
            for action in undo.into_iter().rev() {
                incomplete |= action.apply().is_err();
            }
            if incomplete {
                return Err(AppErrorDto::new(
                    "ai.task_writeback_incomplete",
                    "WSL 写回未能完全回滚，请检查项目及 .toolbox-undo- 文件后再继续",
                ));
            }
            return Err(error);
        }
        for (source, path) in originals {
            if !changes
                .iter()
                .any(|c| c.moved_from.as_deref() == Some(source))
            {
                fs::remove_file(path).map_err(|_| {
                    AppErrorDto::new(
                        "ai.task_writeback_incomplete",
                        "WSL 项目已写入，未能清理 .toolbox-undo- 备份",
                    )
                })?;
            }
        }
        Ok(directories)
    }
}

#[cfg(test)]
mod tests {
    use super::super::Selection;
    use super::*;
    use sha2::{Digest, Sha256};

    #[test]
    #[ignore = "requires a disposable WSL fixture owned by the project user"]
    fn wsl_new_entries_inherit_the_project_owner_without_replacing_existing_files() {
        let path = PathBuf::from(std::env::var_os("TOOLBOX_TEST_WSL_OWNER").unwrap());
        assert!(crate::modules::windows_path::wsl_distribution_for_path(&path).is_some());
        assert_eq!(fs::read_dir(&path).unwrap().count(), 1);
        let existing = path.join("owner-check.test");
        assert_eq!(fs::read(&existing).unwrap(), b"owner-fixture-v1");
        let original = ai_project_files::wsl_file_index(&File::open(&existing).unwrap()).unwrap();
        let binding = Selection::open_project(&path).unwrap();
        let run =
            ProjectRun::open_selected(&path, &binding.identity, &std::env::temp_dir()).unwrap();
        let file_hash = |text: &[u8]| Entry::File(format!("{:x}", Sha256::digest(text)));
        let folder = Change {
            path: "/project/项目 目录".into(),
            before: None,
            after: Some(Entry::Directory),
            bytes: vec![],
            copied_from: None,
            moved_from: None,
        };
        let create = Change {
            path: "/project/项目 目录/收据.txt".into(),
            after: Some(file_hash(b"checked")),
            bytes: b"checked".to_vec(),
            ..folder.clone()
        };
        let edit = Change {
            path: "/project/owner-check.test".into(),
            before: Some(file_hash(b"owner-fixture-v1")),
            ..create.clone()
        };
        let changes = [folder, create, edit];
        let cancel = tokio_util::sync::CancellationToken::new();
        cancel.cancel();
        assert_eq!(
            run.commit_project_files(&changes, &WritebackBudget::new(cancel))
                .unwrap_err()
                .code,
            "ai.cancelled"
        );
        let mut bad = changes.clone();
        bad[1].after = Some(file_hash(b"mismatch"));
        assert!(
            run.commit_project_files(&bad, &WritebackBudget::new(Default::default()))
                .is_err()
        );
        assert!(!path.join("项目 目录").exists());
        assert_eq!(fs::read(&existing).unwrap(), b"owner-fixture-v1");
        run.commit_project_files(&changes, &WritebackBudget::new(Default::default()))
            .unwrap();
        assert_eq!(
            ai_project_files::wsl_file_index(&File::open(&existing).unwrap()).unwrap(),
            original
        );
        assert_eq!(fs::read(&existing).unwrap(), b"checked");
        assert_eq!(
            fs::read(path.join("项目 目录/收据.txt")).unwrap(),
            b"checked"
        );
        assert!(
            run.commit_project_files(&changes, &WritebackBudget::new(Default::default()))
                .is_err()
        );
        use std::os::windows::process::CommandExt;
        let normalized = crate::modules::windows_path::normalize_wsl_unc_path(&path).unwrap();
        let linux_path = format!(
            "/{}",
            normalized
                .to_str()
                .unwrap()
                .split('\\')
                .skip(4)
                .collect::<Vec<_>>()
                .join("/")
        );
        let distribution = crate::modules::windows_path::wsl_distribution_for_path(&path).unwrap();
        let check = r#"import os
root = os.stat('.')
for file in ['owner-check.test', '项目 目录', '项目 目录/收据.txt']:
    node = os.stat(file)
    assert (node.st_uid, node.st_gid) == (root.st_uid, root.st_gid)
assert os.stat('owner-check.test').st_mode & 0o777 == 0o640"#;
        let system = PathBuf::from(std::env::var_os("SystemRoot").unwrap());
        let status = std::process::Command::new(system.join("System32/wsl.exe"))
            .args(["--distribution", &distribution, "--cd"])
            .arg(linux_path)
            .args(["--exec", "/usr/bin/python3", "-I", "-S", "-c", check])
            .creation_flags(windows::Win32::System::Threading::CREATE_NO_WINDOW.0)
            .status()
            .unwrap();
        assert!(status.success());
    }
}
