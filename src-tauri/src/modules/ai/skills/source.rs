use super::{
    registry::{collect, failure, open, plain_dir, safe_under},
    valid_source,
};
use crate::error::{AppResult, ResultExt};
use std::{
    fs,
    path::{Component, Path, PathBuf},
};

#[derive(Clone)]
pub(super) enum InstallSource {
    Local(PathBuf),
    Remote(String),
}

fn invalid_source() -> crate::error::AppErrorDto {
    failure(
        "ai.skill_source_invalid",
        "请提供有效的 Skill 目录、文件、发布包、仓库或技能站点地址",
    )
}

impl InstallSource {
    pub fn parse(raw: &str, base: &Path) -> AppResult<Self> {
        if raw.is_empty()
            || raw.len() > 2048
            || raw.trim() != raw
            || raw.starts_with('-')
            || raw.chars().any(char::is_control)
        {
            return Err(invalid_source());
        }
        let path = Path::new(raw);
        if path.is_absolute() {
            return local(path.to_path_buf());
        }
        if let Ok(relative) = path.strip_prefix(".") {
            return local(base.join(relative));
        }
        if let Ok(url) = reqwest::Url::parse(raw) {
            match url.scheme() {
                "file" => return local(url.to_file_path().map_err(|()| invalid_source())?),
                "http" | "https" | "git" | "ssh"
                    if url.has_host()
                        && url.password().is_none()
                        && (url.username().is_empty()
                            || url.scheme() == "ssh" && git_token(url.username())) =>
                {
                    return Ok(Self::Remote(url.into()));
                }
                _ => {}
            }
        }
        let shorthand = raw
            .strip_prefix("github:")
            .or_else(|| raw.strip_prefix("gitlab:"))
            .unwrap_or(raw);
        let repository = shorthand
            .split_once('#')
            .map_or(shorthand, |(repo, _)| repo);
        if valid_source(repository)
            || repository.split('/').count() >= 2 && repository.split('/').all(git_token)
            || raw
                .strip_prefix("git@")
                .and_then(|source| source.split_once(':'))
                .is_some_and(|(host, repo)| {
                    git_token(host)
                        && repo.split('/').count() >= 2
                        && repo.split('/').all(git_token)
                })
        {
            return Ok(Self::Remote(raw.into()));
        }
        Err(invalid_source())
    }

    pub fn argument(&self) -> &str {
        match self {
            Self::Local(path) => path.to_str().unwrap_or_default(),
            Self::Remote(source) => source,
        }
    }

    pub fn display(&self) -> &str {
        match self {
            Self::Local(_) => self.argument(),
            Self::Remote(source) => source.split_once('?').map_or(source, |(head, _)| head),
        }
    }

    pub fn is_local(&self) -> bool {
        matches!(self, Self::Local(_))
    }

    // The caller confirms the exact host path before staging its contents.
    pub fn stage_local(&self, staging: &Path) -> AppResult<(PathBuf, bool)> {
        let Self::Local(path) = self else {
            return Err(invalid_source());
        };
        let root = path.ancestors().last().ok_or_else(invalid_source)?;
        if !safe_under(root, path) {
            return Err(failure(
                "ai.skill_source_invalid",
                "Skill 来源路径包含重解析点或无法访问",
            ));
        }
        if plain_dir(path) {
            if !safe_under(path, &path.join("SKILL.md")) || !path.join("SKILL.md").is_file() {
                return Err(failure(
                    "ai.skill_source_invalid",
                    "请选择包含 SKILL.md 的 Skill 目录或一个发布包",
                ));
            }
            let package = staging.join("input-skill");
            for (name, bytes) in collect(path)? {
                let target = package.join(name);
                fs::create_dir_all(target.parent().ok_or_else(invalid_source)?)
                    .and_then(|()| fs::write(&target, bytes))
                    .app_error("ai.skill_io_failed", "无法暂存本地 Skill")?;
            }
            Ok((package, false))
        } else {
            let package = staging.join("input-file");
            let mut source = open(path)
                .app_error("ai.skill_source_invalid", "Skill 文件不可读或包含重解析点")?;
            let mut output = fs::OpenOptions::new().write(true).create_new(true).open(&package)
                .app_error("ai.skill_io_failed", "无法新建本地 Skill 暂存文件")?;
            std::io::copy(&mut source, &mut output)
                .app_error("ai.skill_io_failed", "无法暂存本地 Skill 文件")?;
            Ok((package, true))
        }
    }
}

fn git_token(value: &str) -> bool {
    !value.is_empty()
        && !value.starts_with(['-', '.'])
        && value
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || b"._-".contains(&byte))
}

fn local(path: PathBuf) -> AppResult<InstallSource> {
    let path = dunce::simplified(&path).to_path_buf();
    if !path.is_absolute()
        || path.to_str().is_none()
        || path.file_name().is_none()
        || path.components().any(|part| match part {
            Component::Normal(name) => name
                .to_str()
                .is_none_or(|name| super::super::projects::validate_leaf(name).is_err()),
            Component::ParentDir => true,
            #[cfg(windows)]
            Component::Prefix(prefix) => !matches!(
                prefix.kind(),
                std::path::Prefix::Disk(_) | std::path::Prefix::UNC(_, _)
            ),
            _ => false,
        })
    {
        return Err(invalid_source());
    }
    Ok(InstallSource::Local(path))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn install_sources_cover_local_files_and_supported_remote_transports() {
        let directory = tempfile::tempdir().unwrap();
        for raw in [
            "owner/repo@release",
            "gitlab:team/subgroup/repo",
            "https://code.example.test/team/repo.git#main",
            "git://code.example.test/team/repo.git",
            "ssh://git@code.example.test/team/repo.git",
            "git@code.example.test:team/repo.git",
            "https://downloads.example.test/skill.zip?download=1",
        ] {
            assert!(
                !InstallSource::parse(raw, directory.path())
                    .unwrap()
                    .is_local(),
                "{raw}"
            );
        }
        let file = directory.path().join("publisher release.tar.gz");
        assert!(
            InstallSource::parse(file.to_str().unwrap(), directory.path())
                .unwrap()
                .is_local()
        );
        let file_url = reqwest::Url::from_file_path(&file).unwrap();
        assert_eq!(
            InstallSource::parse(file_url.as_str(), directory.path())
                .unwrap()
                .argument(),
            file.to_str().unwrap()
        );
        assert!(
            InstallSource::parse("./release.zip", directory.path())
                .unwrap()
                .is_local()
        );
        for invalid in [
            "--help",
            "ext::tool args",
            "data:text/plain,payload",
            "https://user:secret@code.example.test/skill.zip",
            "https://code.example.test/\ninvalid",
            "../release.zip",
        ] {
            assert!(
                InstallSource::parse(invalid, directory.path()).is_err(),
                "{invalid:?}"
            );
        }
    }
}
