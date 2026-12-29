use super::{
    TeamFile, TeamFileArtifact, TeamFileModelInput, TeamFileResult, TeamFileSource, TeamRoom,
    changed, content::Content, unavailable,
};
use crate::{
    error::{AppErrorDto, AppResult, ResultExt},
    infrastructure::{ai_scope_repository::BoundDirectory, cloud_document_files::ensure_safe_path},
    modules::ai::{attachments, chat::AiChatService, projects},
};
use base64::{Engine as _, engine::general_purpose::STANDARD};
use sha2::{Digest, Sha256};
use std::{
    collections::HashSet,
    fs::{self, File},
    io::{Read, Seek, SeekFrom, Write},
    path::{Path, PathBuf},
    sync::Arc,
};
use tempfile::NamedTempFile;
use tokio::sync::Semaphore;
use tokio_util::sync::CancellationToken;
use uuid::Uuid;

const PAGE_BYTES: usize = 256 * 1024;
const STAGING_PREFIX: &str = ".team-upload-";

pub(in crate::modules::ai) enum TeamFileBody {
    Text(String),
    Original(Vec<u8>),
    Unavailable,
}

pub(in crate::modules::ai::team) enum FileOrigin {
    Upload(StagedUpload),
    Project(String),
    Artifact(TeamFileArtifact, String, String),
}

pub(in crate::modules::ai::team) struct StagedUpload {
    pub room_id: String,
    pub generation: u32,
    pub offset: u64,
    relative_path: String,
    size: u64,
    temp: NamedTempFile,
}

#[derive(Clone)]
pub(in crate::modules::ai) struct FileStore {
    chat: AiChatService,
    root: PathBuf,
    slots: Arc<Semaphore>,
}

fn storage() -> AppErrorDto {
    AppErrorDto::new(
        "ai.team_file_storage",
        "群文件存储不可用，请检查目录权限和磁盘空间",
    )
}

fn invalid_chunk() -> AppErrorDto {
    AppErrorDto::new(
        "ai.team_file_chunk",
        "文件分片无效、顺序错误或文件大小不符，请重新选择",
    )
}

fn check_cancel(token: &CancellationToken) -> AppResult<()> {
    if token.is_cancelled() {
        return Err(AppErrorDto::new("ai.cancelled", "已取消群文件操作"));
    }
    Ok(())
}

fn checked_path(path: &str) -> AppResult<Vec<String>> {
    let parts = path.split('/').map(str::to_owned).collect::<Vec<_>>();
    projects::browser::validate_path(&parts)?;
    Ok(parts)
}

fn validate_label(path: &str) -> AppResult<()> {
    if !path.split('/').all(projects::browser::valid_component) {
        return Err(AppErrorDto::new(
            "ai.project_path_invalid",
            "文件相对路径无效",
        ));
    }
    Ok(())
}

fn copy_path(root: &Path, id: &str) -> AppResult<PathBuf> {
    let id = Uuid::parse_str(id).map_err(|_| unavailable())?;
    let path = root.join(format!("{id}.bin"));
    ensure_safe_path(&path).map_err(|_| storage())?;
    Ok(path)
}

fn stage(root: &Path) -> AppResult<NamedTempFile> {
    ensure_safe_path(root).map_err(|_| storage())?;
    fs::create_dir_all(root).map_err(|_| storage())?;
    ensure_safe_path(root).map_err(|_| storage())?;
    tempfile::Builder::new()
        .prefix(STAGING_PREFIX)
        .suffix(".part")
        .tempfile_in(root)
        .map_err(|_| storage())
}

fn single_file(file: &File) -> AppResult<fs::Metadata> {
    let meta = file.metadata().map_err(|_| unavailable())?;
    if !meta.is_file() {
        return Err(unavailable());
    }
    #[cfg(unix)]
    if std::os::unix::fs::MetadataExt::nlink(&meta) != 1 {
        return Err(unavailable());
    }
    #[cfg(windows)]
    if !crate::infrastructure::platform::windows::ai_project_files::single_link(file)
        .map_err(|_| unavailable())?
    {
        return Err(unavailable());
    }
    Ok(meta)
}

fn revision(file: &File, binding: Option<&BoundDirectory>) -> AppResult<String> {
    let meta = single_file(file)?;
    let mut digest = Sha256::new();
    if let Some(binding) = binding {
        digest.update(serde_json::to_vec(binding).map_err(|_| unavailable())?);
    }
    // Compare handle identity too. A replacement can retain both length and last-write time.
    #[cfg(windows)]
    digest.update(
        crate::infrastructure::platform::windows::ai_project_files::directory_identity(file)
            .map_err(|_| unavailable())?,
    );
    digest.update(meta.len().to_le_bytes());
    digest.update(format!("{:?}", meta.modified().map_err(|_| unavailable())?));
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        digest.update(meta.dev().to_le_bytes());
        digest.update(meta.ino().to_le_bytes());
        digest.update(meta.ctime().to_le_bytes());
        digest.update(meta.ctime_nsec().to_le_bytes());
    }
    Ok(format!("{:x}", digest.finalize()))
}

fn open_copy(path: &Path) -> AppResult<File> {
    #[cfg(windows)]
    let file = crate::infrastructure::platform::windows::ai_project_files::open_marker(path);
    #[cfg(target_os = "linux")]
    let file = {
        use rustix::fs::{Mode, OFlags, open};
        open(
            path,
            OFlags::RDONLY | OFlags::NOFOLLOW | OFlags::NONBLOCK | OFlags::CLOEXEC,
            Mode::empty(),
        )
        .map(File::from)
    };
    #[cfg(not(any(target_os = "linux", windows)))]
    let file = File::open(path);
    let file = file.map_err(|_| unavailable())?;
    single_file(&file)?;
    Ok(file)
}

fn page(file: &mut File, size: u64, offset: u64) -> AppResult<TeamFileResult> {
    let remaining = size.checked_sub(offset).ok_or_else(invalid_chunk)?;
    let mut data = vec![0; remaining.min(PAGE_BYTES as u64) as usize];
    file.seek(SeekFrom::Start(offset)).map_err(|_| changed())?;
    file.read_exact(&mut data).map_err(|_| changed())?;
    let next_offset = offset + data.len() as u64;
    Ok(TeamFileResult::Bytes {
        data_base64: STANDARD.encode(data),
        next_offset,
        done: next_offset == size,
    })
}

fn transfer(
    file: &mut File,
    mut writer: impl Write,
    token: &CancellationToken,
) -> AppResult<String> {
    let mut buf = vec![0; PAGE_BYTES];
    let mut digest = Sha256::new();
    file.rewind().map_err(|_| changed())?;
    let mut remaining = single_file(file)?.len();
    loop {
        check_cancel(token)?;
        let read = file.read(&mut buf).map_err(|_| changed())?;
        if read == 0 {
            if remaining != 0 {
                return Err(changed());
            }
            break;
        }
        remaining = remaining.checked_sub(read as u64).ok_or_else(changed)?;
        writer.write_all(&buf[..read]).map_err(|_| storage())?;
        digest.update(&buf[..read]);
    }
    Ok(format!("{:x}", digest.finalize()))
}

impl StagedUpload {
    pub fn append(&mut self, offset: u64, data: String) -> AppResult<()> {
        if data.is_empty() || data.len() > PAGE_BYTES.div_ceil(3) * 4 {
            return Err(invalid_chunk());
        }
        let bytes = STANDARD.decode(data).map_err(|_| invalid_chunk())?;
        let end = offset
            .checked_add(bytes.len() as u64)
            .ok_or_else(invalid_chunk)?;
        if bytes.len() > PAGE_BYTES || end > self.size || offset > self.offset {
            return Err(invalid_chunk());
        }
        if offset < self.offset {
            if end > self.offset {
                return Err(invalid_chunk());
            }
            let mut previous = vec![0; bytes.len()];
            self.temp
                .seek(SeekFrom::Start(offset))
                .map_err(|_| storage())?;
            self.temp.read_exact(&mut previous).map_err(|_| storage())?;
            return if previous == bytes {
                Ok(())
            } else {
                Err(invalid_chunk())
            };
        }
        self.temp
            .seek(SeekFrom::Start(offset))
            .map_err(|_| storage())?;
        self.temp.write_all(&bytes).map_err(|_| storage())?;
        self.offset = end;
        Ok(())
    }

    pub fn close(self) -> AppResult<()> {
        self.temp.close().map_err(|_| storage())
    }
}

impl FileStore {
    pub fn new(chat: &AiChatService, slots: Arc<Semaphore>) -> Self {
        Self {
            chat: chat.clone(),
            root: chat.agent_scratch().with_file_name("ai-team-files"),
            slots,
        }
    }

    pub async fn blocking<T: Send + 'static>(
        &self,
        work: impl FnOnce() -> AppResult<T> + Send + 'static,
    ) -> AppResult<T> {
        projects::blocking(self.slots.clone(), work).await
    }

    pub(in crate::modules::ai::team) async fn begin(
        &self,
        room: &TeamRoom,
        relative_path: String,
        size: u64,
    ) -> AppResult<StagedUpload> {
        validate_label(&relative_path)?;
        let root = self.root.clone();
        Ok(StagedUpload {
            room_id: room.id.clone(),
            generation: room.generation,
            relative_path,
            size,
            offset: 0,
            temp: self.blocking(move || stage(&root)).await?,
        })
    }

    pub async fn recover(&self, keep: HashSet<String>) -> AppResult<()> {
        let root = self.root.clone();
        self.blocking(move || {
            ensure_safe_path(&root).map_err(|_| storage())?;
            let entries = match fs::read_dir(&root) {
                Ok(entries) => entries,
                Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(()),
                Err(_) => return Err(storage()),
            };
            for entry in entries {
                let entry = entry.map_err(|_| storage())?;
                let Some(name) = entry.file_name().to_str().map(str::to_owned) else {
                    continue;
                };
                let staged = name.starts_with(STAGING_PREFIX) && name.ends_with(".part");
                let orphan = name
                    .strip_suffix(".bin")
                    .is_some_and(|id| Uuid::parse_str(id).is_ok() && !keep.contains(id));
                if (staged || orphan) && entry.file_type().map_err(|_| storage())?.is_file() {
                    ensure_safe_path(&entry.path()).map_err(|_| storage())?;
                    fs::remove_file(entry.path()).map_err(|_| storage())?;
                }
            }
            Ok(())
        })
        .await
    }

    pub async fn remove(&self, files: Vec<TeamFile>) -> AppResult<()> {
        if files.is_empty() {
            return Ok(());
        }
        let root = self.root.clone();
        self.blocking(move || {
            for file in files {
                if file.source == TeamFileSource::Project {
                    continue;
                }
                let path = copy_path(&root, &file.id)?;
                if let Err(error) = fs::remove_file(path)
                    && error.kind() != std::io::ErrorKind::NotFound
                {
                    return Err(storage());
                }
            }
            Ok(())
        })
        .await
    }

    async fn binding(&self, project_id: Option<&str>) -> AppResult<BoundDirectory> {
        self.chat
            .team_project_directory(project_id.ok_or_else(unavailable)?)
            .await
    }

    pub(in crate::modules::ai::team) async fn list_project(
        &self,
        room: &TeamRoom,
        path: Vec<String>,
        after: Option<String>,
        token: CancellationToken,
    ) -> AppResult<TeamFileResult> {
        let binding = self.binding(room.project_id.as_deref()).await?;
        let current = binding.clone();
        let (entries, next_after) = self
            .blocking(move || {
                projects::browser::team_page(&current, &path, after.as_deref(), &token)
            })
            .await?;
        if self.binding(room.project_id.as_deref()).await? != binding {
            return Err(unavailable());
        }
        Ok(TeamFileResult::Entries {
            entries,
            next_after,
        })
    }

    pub(in crate::modules::ai::team) async fn prepare(
        &self,
        room: TeamRoom,
        id: String,
        origin: FileOrigin,
        token: CancellationToken,
    ) -> AppResult<TeamFile> {
        let binding = if matches!(origin, FileOrigin::Project(_)) {
            Some(self.binding(room.project_id.as_deref()).await?)
        } else {
            None
        };
        let root = self.root.clone();
        self.blocking(move || {
            check_cancel(&token)?;
            let mut temp = None;
            let mut artifact = None;
            let (source, relative_path, mut handle) = match origin {
                FileOrigin::Project(path) => {
                    let parts = checked_path(&path)?;
                    let file = projects::browser::open_attachment(
                        binding.as_ref().ok_or_else(unavailable)?,
                        &parts,
                    )?;
                    (TeamFileSource::Project, path, file)
                }
                FileOrigin::Upload(upload) => {
                    if upload.room_id != room.id || upload.generation != room.generation {
                        return Err(unavailable());
                    }
                    if upload.offset != upload.size
                        || single_file(upload.temp.as_file())?.len() != upload.size
                    {
                        return Err(invalid_chunk());
                    }
                    let file = upload.temp.as_file().try_clone().map_err(|_| storage())?;
                    temp = Some(upload.temp);
                    (TeamFileSource::Upload, upload.relative_path, file)
                }
                FileOrigin::Artifact(reference, data, _) => {
                    let path = reference.path.trim_start_matches('/').to_owned();
                    validate_label(&path)?;
                    let mut staged = stage(&root)?;
                    let bytes = STANDARD.decode(data).map_err(|_| unavailable())?;
                    staged.write_all(&bytes).map_err(|_| storage())?;
                    let file = staged.as_file().try_clone().map_err(|_| storage())?;
                    temp = Some(staged);
                    artifact = Some(reference);
                    (TeamFileSource::Artifact, path, file)
                }
            };
            let name = relative_path
                .rsplit('/')
                .next()
                .ok_or_else(unavailable)?
                .to_string();
            let size = single_file(&handle)?.len();
            let before = revision(&handle, binding.as_ref())?;
            let sniff = attachments::normalized_attachment_media_type(&name, "");
            let inspect = size < attachments::FILE_BYTES as u64
                || (sniff.starts_with("image/")
                    && size <= (attachments::PAYLOAD_BYTES / 4 * 3) as u64);
            let mut bytes = Vec::new();
            let sha256 = if inspect {
                transfer(&mut handle, &mut bytes, &token)?
            } else {
                transfer(&mut handle, std::io::sink(), &token)?
            };
            if before != revision(&handle, binding.as_ref())? {
                return Err(changed());
            }
            let content = Content::inspect(&name, inspect.then_some(bytes.as_slice()));
            check_cancel(&token)?;
            drop(handle);
            let source_revision = if let Some(temp) = temp {
                temp.as_file().sync_all().map_err(|_| storage())?;
                let path = copy_path(&root, &id)?;
                let stored = temp.persist_noclobber(&path).map_err(|_| storage())?;
                drop(stored);
                let result = open_copy(&path).and_then(|f| revision(&f, None));
                if result.is_err() {
                    let _ = fs::remove_file(&path);
                }
                result?
            } else {
                before
            };
            Ok(TeamFile {
                id,
                room_id: room.id,
                generation: room.generation,
                name,
                relative_path,
                size,
                mime_type: content.mime_type,
                version: 1,
                source,
                created_at: chrono::Utc::now().to_rfc3339(),
                preview: content.preview,
                model_input: content.model_input,
                reason: content.reason,
                artifact,
                sha256,
                project_id: room.project_id,
                source_revision: Some(source_revision),
            })
        })
        .await
    }

    async fn with_source<T: Send + 'static>(
        &self,
        file: &TeamFile,
        work: impl FnOnce(&mut File, &TeamFile) -> AppResult<T> + Send + 'static,
    ) -> AppResult<T> {
        let binding = if file.source == TeamFileSource::Project {
            Some(self.binding(file.project_id.as_deref()).await?)
        } else {
            None
        };
        let root = self.root.clone();
        let version = file.clone();
        let output = self
            .blocking(move || {
                let mut handle = if let Some(binding) = &binding {
                    projects::browser::open_attachment(
                        binding,
                        &checked_path(&version.relative_path)?,
                    )?
                } else {
                    open_copy(&copy_path(&root, &version.id)?)?
                };
                let before = revision(&handle, binding.as_ref())?;
                if single_file(&handle)?.len() != version.size
                    || version.source_revision.as_ref() != Some(&before)
                {
                    return Err(changed());
                }
                let result = work(&mut handle, &version)?;
                if before != revision(&handle, binding.as_ref())? {
                    return Err(changed());
                }
                Ok((result, binding))
            })
            .await?;
        if let Some(binding) = output.1
            && self.binding(file.project_id.as_deref()).await? != binding
        {
            return Err(unavailable());
        }
        Ok(output.0)
    }

    pub async fn check(&self, file: &TeamFile) -> AppResult<()> {
        self.with_source(file, |_, _| Ok(())).await
    }

    pub async fn read(&self, file: &TeamFile, offset: u64) -> AppResult<TeamFileResult> {
        self.with_source(file, move |handle, file| page(handle, file.size, offset))
            .await
    }

    pub async fn body(&self, file: &TeamFile, token: CancellationToken) -> AppResult<TeamFileBody> {
        self.with_source(file, move |handle, file| {
            check_cancel(&token)?;
            if file.model_input == TeamFileModelInput::Unavailable {
                return Ok(TeamFileBody::Unavailable);
            }
            let mut bytes = Vec::new();
            if transfer(handle, &mut bytes, &token)? != file.sha256 {
                return Err(changed());
            }
            match file.model_input {
                TeamFileModelInput::Text => Content::inspect(&file.name, Some(&bytes))
                    .text
                    .map(TeamFileBody::Text)
                    .ok_or_else(changed),
                TeamFileModelInput::Image | TeamFileModelInput::File => {
                    Ok(TeamFileBody::Original(bytes))
                }
                TeamFileModelInput::Unavailable => Ok(TeamFileBody::Unavailable),
            }
        })
        .await
    }

    pub async fn stage_download(
        &self,
        file: &TeamFile,
        target: PathBuf,
        token: CancellationToken,
    ) -> AppResult<NamedTempFile> {
        let root = self.root.clone();
        self.with_source(file, move |source, file| {
            ensure_safe_path(&target).map_err(|_| storage())?;
            let parent = target.parent().ok_or_else(storage)?;
            if target.starts_with(root) {
                return Err(storage());
            }
            let mut destination = NamedTempFile::new_in(parent)
                .app_error("ai.team_file_export", "无法创建另存文件")?;
            if transfer(source, &mut destination, &token)? != file.sha256 {
                return Err(changed());
            }
            destination.as_file().sync_all().map_err(|_| storage())?;
            Ok(destination)
        })
        .await
    }

    pub async fn publish_download(&self, temp: NamedTempFile, target: PathBuf) -> AppResult<()> {
        self.blocking(move || {
            ensure_safe_path(&target).map_err(|_| storage())?;
            temp.persist(target)
                .map_err(|_| AppErrorDto::new("ai.team_file_export", "无法保存群文件"))?;
            Ok(())
        })
        .await
    }
}
