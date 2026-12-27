use std::collections::{BTreeMap, HashSet};

use chrono::NaiveDate;
use serde::{Deserialize, Serialize};
use specta::Type;

use crate::contracts::DirectoryLocation;
use crate::modules::cloud_documents::domain::{MAX_DEPTH, MAX_ENTITIES, validate_name};
use crate::modules::file_browser::MAX_ENTRY_HANDLES;

#[derive(Clone, Deserialize, Serialize, Type)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct ViewHandoff {
    pub api: Option<crate::modules::api_capture::domain::CaptureViewHandoff>,
    pub database: Option<crate::modules::managed_databases::domain::DatabaseViewHandoff>,
    pub settings: Option<crate::modules::settings_operations::SettingsOperationHandoff>,
    pub schedule: Option<PlannerHandoff>,
    pub explorer: Option<ExplorerHandoff>,
    pub cloud: Option<CloudHandoff>,
    pub prompt: Option<PromptHandoff>,
    pub knowledge: Option<KnowledgeHandoff>,
    pub environment: Option<EnvironmentHandoff>,
    pub chat: Option<ChatHandoff>,
}

#[derive(Clone, Deserialize, Serialize, Type)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct PlannerHandoff {
    pub source: String,
    pub view: String,
    pub anchor: String,
    pub filter: String,
    pub fold: BTreeMap<String, bool>,
    pub status: u8,
    pub sidebar: bool,
    pub sidebar_width: Option<f64>,
    pub rail: bool,
    pub query: String,
    pub edit: Option<PlannerEditHandoff>,
}

#[derive(Clone, Deserialize, Serialize, Type)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct PlannerEditHandoff {
    pub unsaved: bool,
    pub source_id: String,
    pub occurrence: String,
    pub base_version: String,
    pub title: String,
    pub body: String,
    pub child: String,
    pub children: Vec<PlannerChildHandoff>,
}

#[derive(Clone, Deserialize, Serialize, Type)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct PlannerChildHandoff {
    pub id: String,
    pub title: String,
}

#[derive(Clone, Deserialize, Serialize, Type)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct ExplorerHandoff {
    pub hidden_parent: bool,
    pub expanded: Vec<ExplorerEntryHandoff>,
    pub next_offset: f64,
    pub editor: Option<ExplorerEditorHandoff>,
    pub recycle: Option<ExplorerRecycleHandoff>,
    pub section: String,
    pub tree: bool,
    pub show_hidden: bool,
    pub show_next: bool,
    pub selected_drive_id: Option<String>,
    pub location: Option<DirectoryLocation>,
    pub view_preference: String,
    pub sort: String,
    pub offset: f64,
    pub search_open: bool,
    pub search_scope: String,
    pub search_draft: String,
    pub search_regex: bool,
    pub search_match_case: bool,
    pub search_file_type: Option<String>,
    pub selection: Option<ExplorerSelectionHandoff>,
    pub clipboard: Option<ExplorerClipboardHandoff>,
    pub selected: Option<ExplorerEntryHandoff>,
    pub column: Option<ExplorerEntryHandoff>,
    pub search_folder: Option<ExplorerEntryHandoff>,
}

#[derive(Clone, Deserialize, Serialize, Type)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct ExplorerEditorHandoff {
    pub entry_ref: String,
    pub revision: String,
    pub anchor: u32,
    pub head: u32,
    pub scroll_top: f64,
    pub scroll_left: f64,
    pub preview: bool,
}

#[derive(Clone, Deserialize, Serialize, Type)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct ExplorerRecycleHandoff {
    pub sort: String,
    pub descending: bool,
    pub selected_id: Option<String>,
    pub offset: f64,
}

#[derive(Clone, Deserialize, Serialize, Type)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct ExplorerEntryHandoff {
    pub entry_ref: String,
    pub modified_at: Option<String>,
    pub created_at: Option<String>,
    pub size_bytes: Option<i64>,
    pub is_directory: bool,
}

#[derive(Clone, Deserialize, Serialize, Type)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct ExplorerSelectionHandoff {
    pub entries: Vec<ExplorerEntryHandoff>,
    pub directory_ref: String,
    pub anchor: Option<String>,
}

#[derive(Clone, Deserialize, Serialize, Type)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct ExplorerClipboardHandoff {
    pub entries: Vec<ExplorerEntryHandoff>,
    pub mode: String,
}

#[derive(Clone, Deserialize, Serialize, Type)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct CloudHandoff {
    pub home_filter: String,
    pub home_scroll: f64,
    pub library_id: Option<String>,
    pub location: Vec<CloudCrumbHandoff>,
    pub expanded: Vec<String>,
    pub selected_folder_id: Option<String>,
    pub reveal_id: Option<String>,
    pub search: String,
    pub trash: bool,
    pub pinned_only: bool,
    pub pinned_expanded: bool,
    pub library_expanded: bool,
    pub document: Option<CloudOpenHandoff>,
    pub pinned_scroll: f64,
    pub tree_scroll: f64,
}

#[derive(Clone, Deserialize, Serialize, Type)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct CloudCrumbHandoff {
    pub id: String,
    pub name: String,
}

#[derive(Clone, Deserialize, Serialize, Type)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct CloudOpenHandoff {
    pub scroll_left: f64,
    pub id: String,
    pub revision: String,
    pub waiting_for_sync: bool,
    pub anchor: Option<u32>,
    pub head: Option<u32>,
    pub scroll_top: f64,
}

#[derive(Clone, Deserialize, Serialize, Type)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct PromptHandoff {
    pub view: String,
    pub category_id: String,
    pub tag_id: String,
    pub page: u32,
    pub offset: f64,
    pub preview: Option<String>,
}

#[derive(Clone, Deserialize, Serialize, Type)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct KnowledgeHandoff {
    pub base_id: Option<String>,
    pub management_page: String,
    pub section: String,
    pub page: u32,
    pub filter: String,
    pub documents: Option<KnowledgeDocumentsHandoff>,
}

#[derive(Clone, Deserialize, Serialize, Type)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct KnowledgeDocumentsHandoff {
    pub id: String,
    pub page: u32,
    pub page_size: u8,
    pub view: String,
    pub trace_id: Option<String>,
    pub preview_id: Option<String>,
    pub selected: Vec<String>,
}

#[derive(Clone, Deserialize, Serialize, Type)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct EnvironmentHandoff {
    pub scope: String,
    pub path_scope: String,
    pub show_path: bool,
}

#[derive(Clone, Deserialize, Serialize, Type)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct ChatHandoff {
    pub conversation_id: Option<String>,
    pub team_view: String,
    pub workspace_view: String,
    pub room_id: Option<String>,
    pub scroll: Option<ChatScrollHandoff>,
}

#[derive(Clone, Deserialize, Serialize, Type)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct ChatScrollHandoff {
    pub conversation_id: String,
    pub bottom: bool,
    pub top: f64,
}

pub(super) fn uuid(value: &str) -> bool {
    uuid::Uuid::try_parse(value).is_ok_and(|id| id.to_string() == value)
}

fn optional(id: &Option<String>) -> bool {
    id.as_deref().is_none_or(uuid)
}

fn unique(ids: &[String]) -> bool {
    let mut seen = HashSet::new();
    ids.iter().all(|id| uuid(id) && seen.insert(id))
}

fn offset(value: f64) -> bool {
    value.is_finite() && value >= 0.0
}

fn scope(value: &str) -> bool {
    matches!(value, "all" | "windowsUser" | "windowsSystem")
}

fn date(value: &str) -> bool {
    value.len() == 10 && NaiveDate::parse_from_str(value, "%Y-%m-%d").is_ok()
}

impl PlannerHandoff {
    fn valid(&self) -> bool {
        matches!(self.source.as_str(), "personal" | "examples")
            && matches!(self.view.as_str(), "日" | "周" | "月" | "日程" | "看板")
            && date(&self.anchor)
            && self.status < 3
            && self
                .sidebar_width
                .is_none_or(|width| offset(width) && width > 0.0)
            && self.fold.keys().all(|key| {
                !key.is_empty()
                    && !matches!(key.as_str(), "__proto__" | "constructor" | "prototype")
            })
            && self.edit.as_ref().is_none_or(|edit| {
                !edit.source_id.is_empty()
                    && (edit.occurrence == "once"
                        || date(&edit.occurrence)
                        || chrono::NaiveDateTime::parse_from_str(
                            &edit.occurrence,
                            "%Y-%m-%dT%H:%M",
                        )
                        .is_ok())
                    && edit.base_version.len() == 64
                    && edit.base_version.bytes().all(|b| b.is_ascii_hexdigit())
                    && edit
                        .children
                        .iter()
                        .all(|child| uuid(&child.id) && !child.title.trim().is_empty())
            })
    }
}

impl ExplorerEntryHandoff {
    pub fn valid(&self) -> bool {
        uuid(&self.entry_ref)
            && self.size_bytes.is_none_or(|size| size >= 0)
            && [self.modified_at.as_deref(), self.created_at.as_deref()]
                .into_iter()
                .flatten()
                .all(|stamp| chrono::DateTime::parse_from_rfc3339(stamp).is_ok())
    }

    pub fn matches(&self, value: &crate::contracts::DirectoryEntry) -> bool {
        self.entry_ref == value.entry_ref
            && self.modified_at == value.modified_at
            && self.created_at == value.created_at
            && self.size_bytes == value.size_bytes
            && self.is_directory == value.is_directory
            && !value.is_symlink
    }
}

fn entries(values: &[ExplorerEntryHandoff]) -> bool {
    let mut seen = HashSet::new();
    !values.is_empty()
        && values.len() <= MAX_ENTRY_HANDLES
        && values
            .iter()
            .all(|entry| entry.valid() && seen.insert(&entry.entry_ref))
}

fn text_revision(value: &str) -> bool {
    let mut fields = value.split(':');
    fields
        .next()
        .is_some_and(|value| value.parse::<u64>().is_ok())
        && fields
            .next()
            .is_some_and(|value| value.parse::<u128>().is_ok())
        && fields
            .next()
            .is_some_and(|value| value.len() == 16 && value.bytes().all(|b| b.is_ascii_hexdigit()))
        && fields.next().is_none()
}

impl ExplorerHandoff {
    fn valid(&self) -> bool {
        matches!(
            self.section.as_str(),
            "home" | "favorites" | "recycle" | "computer" | "directory"
        ) && matches!(
            self.sort.as_str(),
            "nameAsc" | "nameDesc" | "modifiedDesc" | "modifiedAsc" | "sizeDesc" | "sizeAsc"
        ) && matches!(self.view_preference.as_str(), "auto" | "grid" | "list")
            && offset(self.offset)
            && offset(self.next_offset)
            // Mirror MAX_OPEN_FOLDERS in the existing virtual file tree.
            && self.expanded.len() <= 32
            && (self.expanded.is_empty() || (entries(&self.expanded)
                && self.expanded.iter().all(|entry| entry.is_directory)))
            && self.editor.as_ref().is_none_or(|item| {
                self.selected.as_ref().is_some_and(|entry| entry.entry_ref == item.entry_ref && !entry.is_directory)
                    && text_revision(&item.revision)
                    && offset(item.scroll_top)
                    && offset(item.scroll_left)
            })
            && self.recycle.as_ref().is_none_or(|item| {
                matches!(item.sort.as_str(), "name" | "originalLocation" | "deletedAt" | "sizeBytes")
                    && item.selected_id.as_deref().is_none_or(crate::modules::recycle_bin::valid_id)
                    && offset(item.offset)
            })
            && self
                .location
                .as_ref()
                .is_none_or(|item| uuid(&item.directory_ref))
            && (self.section != "directory" || self.location.is_some())
            && self.search_file_type.as_deref().is_none_or(|kind| {
                matches!(
                    kind,
                    "document" | "image" | "audio" | "video" | "code" | "archive" | "executable"
                )
            })
            && self
                .selected
                .as_ref()
                .is_none_or(ExplorerEntryHandoff::valid)
            && self
                .column
                .as_ref()
                .is_none_or(|item| item.valid() && item.is_directory)
            && self
                .search_folder
                .as_ref()
                .is_none_or(|item| item.valid() && item.is_directory)
            && self.clipboard.as_ref().is_none_or(|item| {
                matches!(item.mode.as_str(), "copy" | "cut") && entries(&item.entries)
            })
            && self.selection.as_ref().is_none_or(|item| {
                uuid(&item.directory_ref) && optional(&item.anchor) && entries(&item.entries)
            })
    }
}

impl CloudHandoff {
    fn valid(&self) -> bool {
        matches!(
            self.home_filter.as_str(),
            "all"
                | "folder"
                | "markdown"
                | "sheet"
                | "board"
                | "text"
                | "image"
                | "webpage"
                | "pdf"
                | "audio"
                | "video"
                | "document"
                | "slides"
                | "other"
        ) && offset(self.home_scroll)
            && optional(&self.library_id)
            && optional(&self.selected_folder_id)
            && optional(&self.reveal_id)
            && self.location.len() <= MAX_DEPTH
            && self
                .location
                .iter()
                .all(|item| uuid(&item.id) && validate_name(&item.name).is_ok())
            && self.expanded.len() <= MAX_ENTITIES
            && unique(&self.expanded)
            && self.document.as_ref().is_none_or(|item| {
                self.library_id.is_some()
                    && uuid(&item.id)
                    && uuid(&item.revision)
                    && offset(item.scroll_top)
                    && offset(item.scroll_left)
            })
            && offset(self.pinned_scroll)
            && offset(self.tree_scroll)
    }
}

impl ViewHandoff {
    pub(super) fn valid(&self) -> bool {
        self.api.as_ref().is_none_or(|page| page.valid())
            && self.database.as_ref().is_none_or(|page| page.valid())
            && self.settings.as_ref().is_none_or(|page| page.valid())
            && self.schedule.as_ref().is_none_or(PlannerHandoff::valid)
            && self.explorer.as_ref().is_none_or(ExplorerHandoff::valid)
            && self.cloud.as_ref().is_none_or(CloudHandoff::valid)
            && self.prompt.as_ref().is_none_or(|page| {
                matches!(page.view.as_str(), "home" | "category" | "tag")
                    && (page.category_id.is_empty() || uuid(&page.category_id))
                    && (page.tag_id.is_empty() || uuid(&page.tag_id))
                    && optional(&page.preview)
                    && offset(page.offset)
            })
            && self
                .environment
                .as_ref()
                .is_none_or(|page| scope(&page.scope) && scope(&page.path_scope))
            && self.knowledge.as_ref().is_none_or(|page| {
                optional(&page.base_id)
                    && matches!(page.management_page.as_str(), "documents" | "configuration")
                    && matches!(
                        page.section.as_str(),
                        "general" | "models" | "storage" | "parsing" | "chunking"
                    )
                    && matches!(page.filter.as_str(), "all" | "favorites")
                    && page.documents.as_ref().is_none_or(|docs| {
                        uuid(&docs.id)
                            && matches!(docs.page_size, 10 | 20 | 50)
                            && matches!(docs.view.as_str(), "grid" | "table")
                            && optional(&docs.trace_id)
                            && optional(&docs.preview_id)
                            && unique(&docs.selected)
                    })
            })
            && self.chat.as_ref().is_none_or(|page| {
                optional(&page.conversation_id)
                    && optional(&page.room_id)
                    && matches!(page.team_view.as_str(), "projects" | "rooms" | "members")
                    && matches!(
                        page.workspace_view.as_str(),
                        "conversation" | "creations" | "schedules"
                    )
                    && page
                        .scroll
                        .as_ref()
                        .is_none_or(|s| uuid(&s.conversation_id) && offset(s.top))
            })
    }
}
