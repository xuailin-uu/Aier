use crate::error::{AppErrorDto, AppResult};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use sha2::{Digest, Sha256};
use std::{
    collections::BTreeMap,
    fs::{self, File},
    io::{BufRead, BufReader, ErrorKind, Read},
    path::{Component, Path, PathBuf},
};

const MAX_HEADER: u64 = 16 * 1024;
// A pinned package is written as an operation receipt. Each input byte can
// occupy four JSON bytes in the persisted array representation.
const MAX_PINNED_BYTES: usize = crate::modules::mcp_plugins::MAX_TOOL_RESULT_BYTES / 4;

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct Record {
    pub id: String,
    pub name: String,
    pub description: String,
    pub root_dir: PathBuf,
    pub source: String,
    pub revision: String,
    pub content_hash: String,
    pub hash_verified: bool,
    pub compatibility: Option<String>,
    pub status: String,
    pub diagnostics: Vec<String>,
    pub requirements: Requirements,
    pub installation: Option<Installation>,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct Installation {
    pub lockfile: PathBuf,
    pub source: String,
    pub commit: Option<String>,
    pub reference: Option<String>,
    pub mode: Option<String>,
}

#[derive(Clone, Debug, Default, Deserialize, Serialize)]
#[serde(default, rename_all = "kebab-case", deny_unknown_fields)]
pub(super) struct Requirements {
    pub commands: Vec<String>,
    pub packages: Vec<String>,
    pub tools: Vec<String>,
    pub credentials: Vec<String>,
}

#[derive(Deserialize)]
struct Metadata {
    name: String,
    description: String,
    compatibility: Option<String>,
    #[serde(rename = "allowed-tools", default)]
    allowed_tools: Option<String>,
    #[serde(default)]
    toolbox: Requirements,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct Snapshot {
    pub record: Record,
    pub reason: String,
    pub body: String,
    pub files: BTreeMap<String, Vec<u8>>,
}

pub(super) fn hash(bytes: &[u8]) -> String {
    format!("{:x}", Sha256::digest(bytes))
}

pub(super) fn failure(code: &'static str, reason: impl Into<String>) -> AppErrorDto {
    AppErrorDto::new(code, reason.into())
}

pub(super) fn valid_name(name: &str) -> bool {
    !name.is_empty()
        && name.len() <= 64
        && name.as_bytes()[0].is_ascii_alphanumeric()
        && name
            .bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-')
}

pub(super) fn safe_relative(path: &Path) -> bool {
    !path.as_os_str().is_empty()
        && path.components().all(|part| {
            let Component::Normal(name) = part else {
                return false;
            };
            name.to_str().is_some_and(|name| {
                !name.is_empty()
                    // Skills may ship dotfiles. Git repository metadata is not a resource.
                    && !name.eq_ignore_ascii_case(".git")
                    && !name.ends_with(['.', ' '])
                    && !name.chars().any(|c| {
                        c.is_control()
                            || matches!(c, ':' | '\\' | '/' | '*' | '?' | '<' | '>' | '|' | '"')
                    })
            })
        })
}

pub(super) fn reparse(meta: &fs::Metadata) -> bool {
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        meta.file_attributes() & 0x400 != 0
    }
    #[cfg(not(windows))]
    {
        meta.file_type().is_symlink()
    }
}

pub(super) fn plain_dir(path: &Path) -> bool {
    fs::symlink_metadata(path).is_ok_and(|m| m.is_dir() && !reparse(&m))
}

pub(super) fn safe_under(base: &Path, target: &Path) -> bool {
    let Ok(relative) = target.strip_prefix(base) else {
        return false;
    };
    let mut current = base.to_path_buf();
    if !plain_dir(&current) {
        return false;
    }
    for part in relative.components() {
        let Component::Normal(name) = part else {
            return false;
        };
        current.push(name);
        match fs::symlink_metadata(&current) {
            Ok(meta) if reparse(&meta) => return false,
            Ok(_) => {}
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => return true,
            Err(_) => return false,
        }
    }
    true
}

// Resolve only the installed package entry. Nested resources and all CLI write paths
// retain their no-reparse checks. A project cannot opt itself into a host directory.
pub(super) fn package_dir(
    base: &Path,
    dir: &Path,
    source: &str,
    custom: &[PathBuf],
) -> Option<PathBuf> {
    if safe_under(base, dir) && plain_dir(dir) {
        return Some(dir.to_owned());
    }
    if source != "user" || !safe_under(base, dir.parent()?) {
        return None;
    }
    let target = dir.canonicalize().ok()?;
    let name = dir.file_name()?;
    let local = base.join(".codex/skills");
    let known_roots = custom
        .iter()
        .filter(|p| p.is_absolute() && p.parent().is_some_and(|b| safe_under(b, p)))
        .chain(std::iter::once(&local).filter(|p| safe_under(base, p)));
    for root in known_roots {
        if let Ok(root) = root.canonicalize()
            && target == root.join(name)
            && plain_dir(&target)
        {
            return Some(target);
        }
    }
    #[cfg(windows)]
    if name == "ego-browser" && super::browser::vendor_directory(&target).is_some() {
        return Some(target);
    }
    None
}

pub(super) fn open(path: &Path) -> std::io::Result<File> {
    let meta = fs::symlink_metadata(path)?;
    if !meta.is_file() || reparse(&meta) {
        return Err(std::io::Error::other("not a regular file"));
    }
    #[cfg(windows)]
    {
        use std::os::windows::fs::OpenOptionsExt;
        let file = fs::OpenOptions::new()
            .read(true)
            .custom_flags(0x00200000)
            .open(path)?;
        let meta = file.metadata()?;
        if !meta.is_file() || reparse(&meta) {
            return Err(std::io::Error::other("not a regular file"));
        }
        Ok(file)
    }
    #[cfg(not(windows))]
    File::open(path)
}

pub(super) fn read(path: &Path, limit: usize) -> std::io::Result<Vec<u8>> {
    let mut bytes = Vec::new();
    open(path)?.take(limit as u64 + 1).read_to_end(&mut bytes)?;
    if bytes.len() > limit {
        return Err(ErrorKind::FileTooLarge.into());
    }
    Ok(bytes)
}

pub(super) fn lock(path: &Path) -> Option<Value> {
    serde_json::from_slice(&read(path, 256 * 1024).ok()?).ok()
}

fn frontmatter(reader: impl Read) -> Result<(Metadata, Vec<u8>), String> {
    let mut reader = BufReader::new(reader.take(MAX_HEADER));
    let mut line = String::new();
    reader
        .read_line(&mut line)
        .map_err(|_| "SKILL.md 头部必须是 UTF-8")?;
    if line.trim_start_matches('\u{feff}').trim_end() != "---" {
        return Err("SKILL.md 缺少 YAML frontmatter".into());
    }
    let mut yaml = String::new();
    loop {
        line.clear();
        if reader
            .read_line(&mut line)
            .map_err(|_| "SKILL.md 头部必须是 UTF-8")?
            == 0
        {
            return Err("SKILL.md 头部未闭合或超过 16 KiB".into());
        }
        if line.trim_end() == "---" {
            break;
        }
        yaml.push_str(&line);
    }
    let info: Metadata = serde_yaml_ng::from_str(&yaml).map_err(|_| "SKILL.md 元数据格式无效")?;
    let valid_spec = |entries: &[String]| {
        entries.len() <= 16
            && entries.iter().all(|value| {
                !value.is_empty() && value.len() <= 128 && !value.chars().any(char::is_control)
            })
    };
    if !valid_name(&info.name)
        || info.description.trim().is_empty()
        || info.description.chars().count() > 1024
        || info
            .compatibility
            .as_ref()
            .is_some_and(|value| value.chars().count() > 500)
        || !valid_spec(&info.toolbox.commands)
        || !valid_spec(&info.toolbox.packages)
        || !valid_spec(&info.toolbox.tools)
        || !valid_spec(&info.toolbox.credentials)
        || info
            .allowed_tools
            .as_ref()
            .is_some_and(|value| value.len() > 2048)
    {
        return Err("SKILL.md 名称、描述、兼容性或执行需求无效".into());
    }
    Ok((info, yaml.into_bytes()))
}

fn missing(error: &std::io::Error) -> bool {
    error.kind() == std::io::ErrorKind::NotFound
}

#[derive(Clone, Default)]
pub(super) struct Registry {
    pub records: BTreeMap<String, Record>,
    pub diagnostics: Vec<String>,
}

impl Registry {
    pub fn scan(project: Option<&Path>, home: Option<&Path>, custom: &[PathBuf]) -> Self {
        let mut registry = Self::default();
        if let Some(project) = project {
            registry.add_root(
                "project",
                project,
                &project.join(".agents/skills"),
                &project.join("skills-lock.json"),
                false,
                custom,
            );
        }
        if let Some(home) = home {
            registry.add_root(
                "user",
                home,
                &home.join(".agents/skills"),
                &home.join(".agents/.skill-lock.json"),
                false,
                custom,
            );
        }
        for root in custom {
            let key = format!(
                "configured-{}",
                &hash(root.to_string_lossy().as_bytes())[..12]
            );
            match root.parent().filter(|_| root.is_absolute()) {
                Some(base) => registry.add_root(
                    &key,
                    base,
                    root,
                    &root.join("skills-lock.json"),
                    true,
                    custom,
                ),
                None => registry.diagnostics.push(format!(
                    "配置的 Skill 目录必须是绝对路径：{}",
                    root.display()
                )),
            }
        }
        registry
    }

    fn add_root(
        &mut self,
        source: &str,
        base: &Path,
        root: &Path,
        lockfile: &Path,
        required: bool,
        custom: &[PathBuf],
    ) {
        if !safe_under(base, root) {
            self.diagnostics.push(format!(
                "无法读取 Skill 目录或目录包含链接：{}",
                root.display()
            ));
            return;
        }
        let entries = match root.read_dir() {
            Ok(entries) => entries,
            Err(error) => {
                if required || !missing(&error) {
                    self.diagnostics
                        .push(format!("无法读取 Skill 目录：{}", root.display()));
                }
                return;
            }
        };
        let lock = if safe_under(base, lockfile) {
            lock(lockfile)
        } else {
            None
        };
        if lock.is_none() && fs::symlink_metadata(lockfile).is_ok() {
            self.diagnostics
                .push(format!("无法读取 CLI 锁文件：{}", lockfile.display()));
        }
        for entry in entries {
            let Ok(entry) = entry else { continue };
            let Some(folder) = entry
                .file_name()
                .into_string()
                .ok()
                .filter(|name| valid_name(name))
            else {
                continue;
            };
            let dir = entry.path();
            if !entry
                .file_type()
                .is_ok_and(|kind| kind.is_dir() || kind.is_symlink())
            {
                continue;
            }
            let id = format!("{source}/{folder}");
            let locked = lock.as_ref().and_then(|value| value["skills"].get(&folder));
            let field = |key| {
                locked
                    .and_then(|entry| entry.get(key))
                    .and_then(Value::as_str)
                    .map(str::to_owned)
            };
            let installation = locked.map(|_| Installation {
                lockfile: lockfile.to_path_buf(),
                source: field("source").unwrap_or_default(),
                commit: field("commit"),
                reference: field("ref"),
                mode: field("installMode"),
            });
            let mut record = Record {
                id: id.clone(),
                name: folder,
                description: String::new(),
                root_dir: dir.clone(),
                source: source.to_owned(),
                revision: field("commit").or_else(|| field("ref")).unwrap_or_default(),
                content_hash: field("computedHash").unwrap_or_default(),
                hash_verified: false,
                status: "installed".into(),
                compatibility: None,
                diagnostics: Vec::new(),
                requirements: Requirements::default(),
                installation,
            };
            let metadata = if let Some(package) = package_dir(base, &dir, source, custom) {
                open(&package.join("SKILL.md"))
                    .map_err(|_| "SKILL.md 缺失、不可读或是重解析点".to_owned())
                    .and_then(frontmatter)
            } else {
                Err("Skill 目录失效或包含重解析点".into())
            };
            match metadata {
                Ok((meta, header)) => {
                    record.name = meta.name;
                    record.description = meta.description.trim().into();
                    record.compatibility = meta.compatibility;
                    record.requirements = meta.toolbox;
                    if let Some(tools) = meta.allowed_tools {
                        record
                            .requirements
                            .tools
                            .extend(tools.split_ascii_whitespace().take(16).map(str::to_owned));
                        record.requirements.tools.sort();
                        record.requirements.tools.dedup();
                    }
                    if record.content_hash.is_empty() {
                        record.content_hash = hash(&header);
                    }
                    if record.revision.is_empty() {
                        record.revision = record.content_hash.clone();
                    }
                }
                Err(error) => {
                    record.status = "blocked".into();
                    record.diagnostics.push(error);
                }
            }
            self.records.insert(id, record);
        }
    }

    pub fn resolve(&self, id: &str) -> AppResult<&Record> {
        if let Some(entry) = self.records.get(id) {
            return Ok(entry);
        }
        let matches: Vec<_> = self
            .records
            .values()
            .filter(|entry| entry.name == id)
            .collect();
        match matches.as_slice() {
            [entry] => Ok(*entry),
            [] => Err(failure(
                "ai.skill_not_found",
                "找不到该 Skill，请搜索并使用完整 ID",
            )),
            _ => Err(failure(
                "ai.skill_ambiguous",
                format!(
                    "Skill 同名，请指定 ID：{}",
                    matches
                        .iter()
                        .map(|entry| entry.id.as_str())
                        .collect::<Vec<_>>()
                        .join(", ")
                ),
            )),
        }
    }
}

pub(super) fn snapshot(record: &Record, reason: &str) -> AppResult<Snapshot> {
    let mut record = record.clone();
    if record.status == "blocked" {
        return Err(failure("ai.skill_blocked", record.diagnostics.join("。")));
    }
    if !plain_dir(&record.root_dir) {
        return Err(failure(
            "ai.skill_changed",
            "Skill 目录已变更，请刷新注册表",
        ));
    }
    let files = collect(&record.root_dir)?;
    let manifest = files
        .get("SKILL.md")
        .ok_or_else(|| failure("ai.skill_blocked", "SKILL.md 缺失"))?;
    let body = String::from_utf8(manifest.clone())
        .map_err(|_| failure("ai.skill_blocked", "SKILL.md 必须是 UTF-8"))?;
    let (current, _) =
        frontmatter(manifest.as_slice()).map_err(|err| failure("ai.skill_blocked", err))?;
    if current.name != record.name
        || current.description.trim() != record.description
        || current.compatibility != record.compatibility
    {
        return Err(failure(
            "ai.skill_changed",
            "Skill 元数据已变更，请刷新注册表",
        ));
    }
    record.content_hash = content_hash(&files);
    record.hash_verified = true;
    record.revision = record
        .installation
        .as_ref()
        .and_then(|entry| entry.commit.clone())
        .unwrap_or_else(|| record.content_hash.clone());
    Ok(Snapshot {
        record,
        reason: reason.into(),
        body,
        files,
    })
}

pub(super) fn content_hash(files: &BTreeMap<String, Vec<u8>>) -> String {
    let mut hash = Sha256::new();
    for (name, bytes) in files {
        hash.update((name.len() as u64).to_be_bytes());
        hash.update(name.as_bytes());
        hash.update((bytes.len() as u64).to_be_bytes());
        hash.update(bytes);
    }
    format!("{:x}", hash.finalize())
}

pub(super) fn collect(root: &Path) -> AppResult<BTreeMap<String, Vec<u8>>> {
    fn invalid_resource(reason: impl Into<String>) -> AppErrorDto {
        failure("ai.skill_resource_invalid", reason)
    }

    fn read_error(error: std::io::Error) -> AppErrorDto {
        if error.kind() == ErrorKind::FileTooLarge {
            return invalid_resource(format!(
                "Skill 资源总大小超过 {} MiB",
                MAX_PINNED_BYTES / (1024 * 1024)
            ));
        }
        invalid_resource(format!("无法读取 Skill 资源（{}）", error.kind()))
    }

    fn walk(
        root: &Path,
        path: &Path,
        depth: usize,
        bytes: &mut usize,
        files: &mut BTreeMap<String, Vec<u8>>,
    ) -> AppResult<()> {
        if depth > 8 {
            return Err(invalid_resource("Skill 资源目录深度超过 8 层"));
        }
        if !plain_dir(path) {
            return Err(invalid_resource("Skill 资源目录不可读或包含重解析点"));
        }
        for entry in path.read_dir().map_err(read_error)? {
            let entry = entry.map_err(read_error)?;
            let item = entry.path();
            let relative = item
                .strip_prefix(root)
                .map_err(|_| invalid_resource("Skill 资源路径超出安装包范围"))?;
            if !safe_relative(relative) {
                return Err(invalid_resource("Skill 包含无效的资源路径"));
            }
            let metadata = fs::symlink_metadata(&item).map_err(read_error)?;
            if reparse(&metadata) {
                return Err(invalid_resource("Skill 资源包含符号链接或重解析点"));
            }
            if metadata.is_dir() {
                walk(root, &item, depth + 1, bytes, files)?;
                continue;
            }
            let data = read(&item, MAX_PINNED_BYTES - *bytes).map_err(read_error)?;
            *bytes += data.len();
            files.insert(relative.to_string_lossy().replace('\\', "/"), data);
        }
        Ok(())
    }
    let mut files = BTreeMap::new();
    walk(root, root, 0, &mut 0, &mut files)?;
    Ok(files)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn skill(root: &Path, folder: &str, body: &[u8]) -> PathBuf {
        let dir = root.join(folder);
        fs::create_dir_all(dir.join("scripts")).unwrap();
        fs::write(dir.join("SKILL.md"), body).unwrap();
        dir
    }

    #[test]
    fn discovers_by_source_and_defers_invalid_body_until_activation() {
        let project = tempfile::tempdir().unwrap();
        let home = tempfile::tempdir().unwrap();
        let project_root = project.path().join(".agents/skills");
        let mut body =
            b"---\nname: sample\ndescription: >-\n  Describe the task\n  in multiple lines.\n---\n"
                .to_vec();
        body.push(255);
        skill(&project_root, "sample", &body);
        skill(&project_root, "broken", b"no header");
        skill(
            &home.path().join(".agents/skills"),
            "sample",
            b"---\nname: sample\ndescription: User scope\n---\nUser body",
        );
        let registry = Registry::scan(Some(project.path()), Some(home.path()), &[]);
        assert_eq!(registry.records.len(), 3);
        assert_eq!(
            registry.resolve("sample").unwrap_err().code,
            "ai.skill_ambiguous"
        );
        let project = registry.resolve("project/sample").unwrap();
        assert_eq!(project.description, "Describe the task in multiple lines.");
        assert_eq!(
            snapshot(project, "explicit").unwrap_err().code,
            "ai.skill_blocked"
        );
        assert_eq!(
            registry.resolve("project/broken").unwrap().status,
            "blocked"
        );
        assert_eq!(
            snapshot(registry.resolve("user/sample").unwrap(), "automatic")
                .unwrap()
                .record
                .status,
            "installed"
        );
    }

    #[test]
    fn body_and_resource_changes_create_a_new_hash_without_changing_pinned_bytes() {
        let project = tempfile::tempdir().unwrap();
        let root = project.path().join(".agents/skills");
        let dir = skill(
            &root,
            "demo",
            b"---\nname: demo\ndescription: Run task\n---\nBody",
        );
        let script = dir.join("scripts/run.py");
        fs::write(&script, "first").unwrap();
        let registry = Registry::scan(Some(project.path()), None, &[]);
        let record = registry.resolve("project/demo").unwrap();
        let previous = snapshot(record, "automatic").unwrap();
        fs::write(&script, "second").unwrap();
        let current = snapshot(record, "automatic").unwrap();
        assert_ne!(previous.record.content_hash, current.record.content_hash);
        assert_eq!(previous.files["scripts/run.py"], b"first");
        assert_eq!(current.files["scripts/run.py"], b"second");
    }

    #[test]
    fn dotfiles_are_valid_resources_without_allowing_git_metadata_or_traversal() {
        assert!(safe_relative(Path::new(
            "modules/code-analysis/.gitattributes"
        )));
        assert!(safe_relative(Path::new(
            "modules/code-analysis/extract/rust/.gitignore"
        )));
        for unsafe_path in [
            ".git",
            "modules/.GIT/config",
            "modules/../.gitignore",
            "/.gitignore",
            "modules/.gitignore:stream",
            "modules/.gitignore ",
        ] {
            assert!(!safe_relative(Path::new(unsafe_path)), "{unsafe_path}");
        }
    }

    #[cfg(unix)]
    #[test]
    fn user_skill_links_only_read_packages_in_known_roots() {
        use std::os::unix::fs::symlink;
        let home = tempfile::tempdir().unwrap();
        let global = home.path().join(".agents/skills");
        fs::create_dir_all(&global).unwrap();
        let origin = skill(
            &home.path().join(".codex/skills"),
            "sample",
            b"---\nname: sample\ndescription: Linked skill\n---\nInstructions",
        );
        let entry = global.join("sample");
        symlink(&origin, &entry).unwrap();
        let registry = Registry::scan(None, Some(home.path()), &[]);
        assert_eq!(registry.resolve("user/sample").unwrap().status, "installed");
        assert_eq!(package_dir(home.path(), &entry, "project", &[]), None);
        assert!(!safe_under(home.path(), &entry));
        fs::remove_file(&entry).unwrap();
        symlink(home.path(), &entry).unwrap();
        assert_eq!(package_dir(home.path(), &entry, "user", &[]), None);
    }

    #[cfg(unix)]
    #[test]
    fn rejects_resources_and_roots_that_redirect_outside_the_skill() {
        use std::os::unix::fs::symlink;
        let project = tempfile::tempdir().unwrap();
        let root = project.path().join(".agents/skills");
        let dir = skill(
            &root,
            "demo",
            b"---\nname: demo\ndescription: Run task\n---\nBody",
        );
        symlink("/etc/passwd", dir.join("scripts/.gitignore")).unwrap();
        let registry = Registry::scan(Some(project.path()), None, &[]);
        let error = snapshot(registry.resolve("project/demo").unwrap(), "automatic").unwrap_err();
        assert_eq!(error.code, "ai.skill_resource_invalid");
        assert!(error.message.contains("重解析点"));
        symlink("/tmp", root.join("bad")).unwrap();
        let registry = Registry::scan(Some(project.path()), None, &[]);
        assert_eq!(registry.resolve("project/bad").unwrap().status, "blocked");
    }
}
