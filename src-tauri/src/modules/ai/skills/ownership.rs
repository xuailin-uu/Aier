use super::registry::{failure, hash, plain_dir, read};
use crate::error::{AppResult, ResultExt};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::{
    collections::BTreeMap,
    fs,
    io::{ErrorKind, Write},
    path::{Path, PathBuf},
};

const MAX_RECORD: usize = 256 * 1024;

#[derive(Default, Deserialize, Serialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(super) struct Ownership {
    pub targets: BTreeMap<String, Value>,
    pub files: BTreeMap<String, String>,
}

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct Stored {
    version: u8,
    files: BTreeMap<String, String>,
    targets: BTreeMap<String, Value>,
}

fn record_dir(scratch: &Path) -> AppResult<PathBuf> {
    let root = scratch
        .parent()
        .ok_or_else(|| failure("ai.skill_io_failed", "无法定位 Skill 管理记录"))?;
    Ok(root.join("skill-installations"))
}

fn path(scratch: &Path, base: &Path, name: &str) -> AppResult<PathBuf> {
    let base = base.to_string_lossy();
    #[cfg(windows)]
    let base = base.to_lowercase();
    let key = hash(format!("{base}\n{name}").as_bytes());
    Ok(record_dir(scratch)?.join(format!("{key}.json")))
}

pub(super) fn load(scratch: &Path, base: &Path, name: &str) -> AppResult<Option<Ownership>> {
    let path = path(scratch, base, name)?;
    match read(&path, MAX_RECORD) {
        Ok(bytes) => {
            let record: Stored = serde_json::from_slice(&bytes)
                .app_error("ai.skill_state_invalid", "Skill 安装记录格式无效")?;
            if record.version != 1 {
                return Err(failure(
                    "ai.skill_state_invalid",
                    "Skill 安装记录版本不支持",
                ));
            }
            Ok(Some(Ownership {
                targets: record.targets,
                files: record.files,
            }))
        }
        Err(error) if error.kind() == ErrorKind::NotFound => Ok(None),
        Err(error) => Err(error).app_error("ai.skill_io_failed", "无法读取 Skill 安装记录"),
    }
}

pub(super) fn save(scratch: &Path, base: &Path, name: &str, ownership: Ownership) -> AppResult<()> {
    let directory = record_dir(scratch)?;
    fs::create_dir_all(&directory).app_error("ai.skill_io_failed", "无法准备 Skill 管理目录")?;
    if !plain_dir(&directory) {
        return Err(failure("ai.skill_io_failed", "Skill 管理目录包含重解析点"));
    }
    let mut temp = tempfile::NamedTempFile::new_in(directory)
        .app_error("ai.skill_io_failed", "无法准备 Skill 安装记录")?;
    let content = serde_json::to_vec(&Stored {
        version: 1,
        files: ownership.files,
        targets: ownership.targets,
    })
    .app_error("ai.skill_state_invalid", "无法编码 Skill 安装记录")?;
    if content.len() > MAX_RECORD {
        return Err(failure("ai.skill_state_invalid", "Skill 安装记录超过上限"));
    }
    temp.write_all(&content)
        .and_then(|()| temp.as_file().sync_all())
        .app_error("ai.skill_io_failed", "无法保存 Skill 安装记录")?;
    temp.persist(path(scratch, base, name)?)
        .app_error("ai.skill_io_failed", "无法发布 Skill 安装记录")?;
    Ok(())
}
