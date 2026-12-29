use super::{TeamRoom, TeamState};
use crate::error::{AppErrorDto, AppResult};
use serde::{Deserialize, Serialize};
use specta::Type;
use std::collections::HashSet;

mod content;
mod delivery;
mod document;
pub(super) use delivery::deliveries;
pub(super) use document::document_title;
mod storage;
pub(super) use storage::{FileOrigin, StagedUpload};
pub(in crate::modules::ai) use storage::{FileStore, TeamFileBody};

#[derive(Clone, Debug, Deserialize, Serialize, Type, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub enum TeamFileSource {
    Upload,
    Project,
    Artifact,
}

#[derive(Clone, Copy, Debug, Deserialize, Serialize, Type, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub enum TeamFilePreview {
    Image,
    Audio,
    Video,
    Text,
    Binary,
}

#[derive(Clone, Copy, Debug, Deserialize, Serialize, Type, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub enum TeamFileModelInput {
    Image,
    Text,
    File,
    Unavailable,
}

#[derive(Clone, Debug, Deserialize, Serialize, Type, PartialEq, Eq)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct TeamFileArtifact {
    pub conversation_id: String,
    pub message_id: String,
    pub call_id: String,
    pub path: String,
}

#[derive(Clone, Debug, Deserialize, Serialize, Type)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct TeamFile {
    pub id: String,
    pub room_id: String,
    pub generation: u32,
    pub name: String,
    pub relative_path: String,
    pub size: u64,
    pub mime_type: String,
    pub version: u32,
    pub source: TeamFileSource,
    pub created_at: String,
    pub preview: TeamFilePreview,
    pub model_input: TeamFileModelInput,
    pub reason: Option<String>,
    pub artifact: Option<TeamFileArtifact>,
    pub sha256: String,
    pub project_id: Option<String>,
    pub source_revision: Option<String>,
}

#[derive(Debug, Deserialize, Type)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct TeamFileRequest {
    pub room_id: String,
    pub generation: u32,
    pub action: TeamFileAction,
}

#[derive(Debug, Deserialize, Type)]
#[serde(
    tag = "kind",
    rename_all = "camelCase",
    rename_all_fields = "camelCase",
    deny_unknown_fields
)]
pub enum TeamFileAction {
    Begin {
        relative_path: String,
        size: u64,
    },
    Append {
        upload_id: String,
        offset: u64,
        data_base64: String,
    },
    Finish {
        upload_id: String,
    },
    Cancel {
        upload_id: String,
    },
    ListProject {
        relative_path: Vec<String>,
        after: Option<String>,
    },
    Project {
        relative_path: String,
    },
    Artifact {
        conversation_id: String,
        message_id: String,
        call_id: String,
        path: String,
    },
    Read {
        file_id: String,
        offset: u64,
    },
    Preview {
        file_id: String,
    },
    Download {
        file_id: String,
    },
    Remove {
        file_id: String,
    },
}

#[derive(Debug, Serialize, Type)]
#[serde(
    tag = "kind",
    rename_all = "camelCase",
    rename_all_fields = "camelCase"
)]
pub enum TeamFileResult {
    Entries {
        entries: Vec<crate::modules::ai::chat::AiProjectFileEntry>,
        next_after: Option<String>,
    },
    Upload {
        upload_id: String,
        offset: u64,
    },
    File {
        file: TeamFile,
    },
    Bytes {
        data_base64: String,
        next_offset: u64,
        done: bool,
    },
    Preview {
        text: Option<String>,
        reason: Option<String>,
    },
    Saved {
        saved: bool,
    },
    Done,
}

pub(super) fn unavailable() -> AppErrorDto {
    AppErrorDto::new(
        "ai.team_file_unavailable",
        "群文件不存在、已移除或当前无权访问",
    )
}

pub(super) fn changed() -> AppErrorDto {
    AppErrorDto::new(
        "ai.team_file_changed",
        "文件来源或内容已变化，请重新选择文件",
    )
}

impl TeamFile {
    pub(super) fn belongs_to(&self, room: &TeamRoom) -> bool {
        self.room_id == room.id
            && self.generation == room.generation
            && self.project_id == room.project_id
    }

    pub(super) fn same_series(&self, other: &Self) -> bool {
        self.room_id == other.room_id
            && self.generation == other.generation
            && self.source == other.source
            && self.relative_path == other.relative_path
    }
}

impl TeamFileArtifact {
    fn delivery_key(&self, room: &TeamRoom) -> String {
        use sha2::{Digest, Sha256};
        let mut hash = Sha256::new();
        hash.update(room.generation.to_le_bytes());
        for field in [
            room.id.as_str(),
            room.project_id.as_deref().unwrap_or_default(),
            &self.conversation_id,
            &self.message_id,
            &self.call_id,
            &self.path,
        ] {
            hash.update((field.len() as u64).to_le_bytes());
            hash.update(field.as_bytes());
        }
        format!("{:x}", hash.finalize())
    }
}

impl TeamState {
    pub(super) fn artifact_removed(&self, room: &TeamRoom, reference: &TeamFileArtifact) -> bool {
        self.removed_artifacts
            .get(&room.id)
            .is_some_and(|removed| removed.contains(&reference.delivery_key(room)))
    }

    pub(super) fn known_artifact(
        &self,
        room: &TeamRoom,
        reference: &TeamFileArtifact,
    ) -> Option<&TeamFile> {
        self.files
            .iter()
            .find(|file| file.belongs_to(room) && file.artifact.as_ref() == Some(reference))
    }

    pub(super) fn remove_file_version(&mut self, room: &TeamRoom, id: &str) -> AppResult<TeamFile> {
        let version = self.room_file(room, id)?.clone();
        if let Some(reference) = &version.artifact {
            self.removed_artifacts
                .entry(room.id.clone())
                .or_default()
                .insert(reference.delivery_key(room));
        }
        self.files.retain(|file| file.id != id);
        Ok(version)
    }

    pub(super) fn file_room(&self, id: &str, generation: u32) -> AppResult<&TeamRoom> {
        self.rooms
            .iter()
            .find(|room| room.id == id && room.generation == generation)
            .ok_or_else(unavailable)
    }

    pub(super) fn room_file(&self, room: &TeamRoom, id: &str) -> AppResult<&TeamFile> {
        self.files
            .iter()
            .find(|file| file.id == id && file.belongs_to(room))
            .ok_or_else(unavailable)
    }

    pub(super) fn validate_files(&self, room: &TeamRoom, file_ids: &[String]) -> AppResult<()> {
        let mut seen = HashSet::new();
        for id in file_ids {
            if !seen.insert(id) {
                return Err(AppErrorDto::new(
                    "ai.attachment_duplicate",
                    "附件版本不能重复",
                ));
            }
            self.room_file(room, id)?;
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests;
