use super::*;
use crate::modules::ai::{
    agent::AgentToolStatus,
    team::files::{
        FileOrigin, FileStore, StagedUpload, TeamFileBody, changed, deliveries, unavailable,
    },
};
use tauri_plugin_dialog::DialogExt;
use uuid::Uuid;

fn document_origin(reference: TeamFileArtifact, report: String) -> FileOrigin {
    use base64::{Engine as _, engine::general_purpose::STANDARD};
    FileOrigin::Artifact(reference, STANDARD.encode(report.as_bytes()), report)
}

impl TeamJob {
    fn artifact_call(&self) -> Option<(&AiChatMessage, &str)> {
        let message = self.attempts.last()?;
        if self.status != "done"
            || message.status != AiChatMessageStatus::Completed
            || message.agent_failure_code.is_some()
            || self.run_ids.last() != Some(&message.conversation_id)
        {
            return None;
        }
        let call = message
            .tool_calls
            .iter()
            .rev()
            .find(|call| call.change_summary.is_some())?;
        (call.status == AgentToolStatus::Completed).then_some((message, call.id.as_str()))
    }

    pub(in crate::modules::ai::team) fn owns_delivery(
        &self,
        turn: &TeamTurn,
        reference: &TeamFileArtifact,
    ) -> bool {
        if reference.call_id.is_empty() {
            return self.document_reference(turn).as_ref() == Some(reference);
        }
        self.artifact_call().is_some_and(|(message, call)| {
            message.conversation_id == reference.conversation_id
                && message.id == reference.message_id
                && call == reference.call_id
        })
    }
}

fn delivery<'a>(
    state: &'a TeamState,
    room: &TeamRoom,
    reference: &TeamFileArtifact,
) -> Option<(&'a TeamTurn, &'a TeamJob)> {
    state
        .turns
        .iter()
        .filter(|turn| {
            !turn.legacy
                && state.is_current_plan(turn)
                && turn.room_id == room.id
                && turn.generation == room.generation
                && turn.project_id == room.project_id
        })
        .find_map(|turn| {
            turn.jobs
                .iter()
                .find(|job| job.owns_delivery(turn, reference))
                .map(|job| (turn, job))
        })
}

fn pending_deliveries(turn: &TeamTurn) -> impl Iterator<Item = (&TeamJob, &AiChatMessage, &str)> {
    turn.jobs.iter().filter_map(|job| {
        let (message, call_id) = job.artifact_call()?;
        (!turn
            .indexed_artifact_runs
            .contains(&message.conversation_id))
        .then_some((job, message, call_id))
    })
}

#[derive(PartialEq, Eq)]
struct ProjectRevision {
    turn_id: String,
    prior_file_id: String,
    report: String,
    newest_first: Vec<(TeamFileArtifact, String)>,
}

impl TeamState {
    fn project_revisions(&self, turn: &TeamTurn) -> Vec<ProjectRevision> {
        let Some((room, jobs)) = self.delivery_jobs(turn) else {
            return Vec::new();
        };
        let project = delivery::project_files(turn, &jobs);
        let mut revisions = Vec::new();
        for (path, predecessors) in project.predecessors {
            let Some(current) = project.accepted.get(&path) else {
                continue;
            };
            let mut newest_first = Vec::new();
            let mut report = None;
            for (run, digest) in std::iter::once(current).chain(&predecessors) {
                let Some((job, message, call_id)) = jobs.iter().find_map(|job| {
                    let (message, call_id) = job.artifact_call()?;
                    (message.conversation_id == *run).then_some((job, message, call_id))
                }) else {
                    break;
                };
                let reference = TeamFileArtifact {
                    conversation_id: run.clone(),
                    message_id: message.id.clone(),
                    call_id: call_id.to_owned(),
                    path: path.clone(),
                };
                if self.artifact_removed(room, &reference) {
                    break;
                }
                let known = self.known_artifact(room, &reference);
                newest_first.push((reference, digest.clone()));
                if let Some(file) = known {
                    if file.source == TeamFileSource::Artifact
                        && file.sha256.eq_ignore_ascii_case(digest)
                        && self
                            .files
                            .iter()
                            .rev()
                            .find(|f| f.same_series(file))
                            .is_some_and(|latest| latest.id == file.id)
                        && let Some(report) = report
                    {
                        revisions.push(ProjectRevision {
                            turn_id: turn.id.clone(),
                            prior_file_id: file.id.clone(),
                            report,
                            newest_first,
                        });
                    }
                    break;
                }
                if report.is_none() {
                    let Some(paths) = routing::published_project_files(job) else {
                        break;
                    };
                    if !deliveries(&job.report, &paths.keys().collect::<Vec<_>>()).contains(&path) {
                        break;
                    }
                    report = Some(job.report.clone());
                }
            }
        }
        revisions
    }

    fn can_recover_files(&self, turn: &TeamTurn) -> bool {
        !turn.legacy
            && self.is_current_plan(turn)
            && matches!(turn.status.as_str(), "done" | "partial")
            && self.rooms.iter().any(|room| {
                room.id == turn.room_id
                    && room.generation == turn.generation
                    && room.project_id == turn.project_id
            })
    }
    pub(in crate::modules::ai::team) fn pending_artifact_turns(&self) -> Vec<String> {
        self.turns
            .iter()
            .filter(|t| {
                self.can_recover_files(t)
                    && (pending_deliveries(t).next().is_some()
                        || !self.project_revisions(t).is_empty()
                        || t.jobs
                            .iter()
                            .any(|job| self.missing_document(t, job).is_some()))
            })
            .map(|t| t.id.clone())
            .collect()
    }

    pub(in crate::modules::ai::team) fn register_file_version(
        &mut self,
        current: &TeamRoom,
        file: &TeamFile,
        report: Option<&str>,
    ) -> AppResult<TeamFile> {
        if !file.belongs_to(current) {
            return Err(unavailable());
        }
        if let Some(reference) = &file.artifact {
            if self.artifact_removed(current, reference) {
                return Err(unavailable());
            }
            if let Some(existing) = self.known_artifact(current, reference) {
                return Ok(existing.clone());
            }
        }
        let mut version = file.clone();
        if let Some(latest) = self.files.iter().rev().find(|f| f.same_series(file)) {
            if latest.sha256 == file.sha256
                && latest.artifact == file.artifact
                && (file.source != TeamFileSource::Project
                    || latest.source_revision == file.source_revision)
            {
                return Ok(latest.clone());
            }
            version.version = latest.version.checked_add(1).ok_or_else(changed)?;
        }
        if let Some(reference) = &version.artifact {
            let (turn, job) = delivery(self, current, reference).ok_or_else(unavailable)?;
            if Some(job.report.as_str()) != report {
                return Err(unavailable());
            }
            if reference.call_id.is_empty() {
                use sha2::{Digest, Sha256};
                if self.missing_document(turn, job).as_ref() != Some(reference)
                    || format!("{:x}", Sha256::digest(job.report.as_bytes())) != file.sha256
                {
                    return Err(unavailable());
                }
            }
            if !reference.call_id.is_empty()
                && self.messages.iter().any(|m| m.is_delivery_for(turn))
            {
                let turn = turn.clone();
                self.files.push(version.clone());
                self.publish_result(&turn)?;
                return Ok(version);
            }
            let location = (reference.call_id.is_empty() && turn.project_id.is_some())
                .then(|| routing::document_location(job, &file.sha256));
            let turn_id = turn.id.clone();
            let reply = self
                .messages
                .iter()
                .rposition(|message| {
                    message.turn_id == turn_id
                        && message.run_id.as_ref() == Some(&reference.conversation_id)
                })
                .or_else(|| {
                    if reference.path.starts_with("/project/")
                        && let Some((_, jobs)) = self.delivery_jobs(turn)
                        && !delivery::project_files(turn, &jobs)
                            .accepted
                            .get(&reference.path)
                            .is_some_and(|(owner, hash)| {
                                owner == &reference.conversation_id
                                    && hash.eq_ignore_ascii_case(&version.sha256)
                            })
                    {
                        return None;
                    }
                    self.messages
                        .iter()
                        .rposition(|message| message.turn_id == turn_id && message.author.is_some())
                });
            if let Some(i) = reply {
                self.messages[i].file_ids.push(version.id.clone());
                if let Some(location) = location {
                    self.messages[i].body.push_str("\n\n");
                    self.messages[i].body.push_str(&location);
                }
            }
        }
        self.files.push(version.clone());
        Ok(version)
    }
}

struct Upload {
    id: String,
    registry: TaskRegistry,
    finished: CancellationToken,
    room_id: String,
    generation: u32,
    cancellation: CancellationToken,
    staged: Arc<Mutex<Option<StagedUpload>>>,
}

impl Upload {
    fn finish(&self, state: TaskState) {
        self.registry.set_state(&self.id, state);
        self.registry.remove(&self.id);
        self.finished.cancel();
    }
}

impl Drop for Upload {
    fn drop(&mut self) {
        if !self.finished.is_cancelled() {
            self.finish(TaskState::Cancelled);
        }
    }
}

pub(super) struct FileService {
    store: FileStore,
    uploads: Mutex<HashMap<String, Arc<Upload>>>,
    picker: Arc<Semaphore>,
}

impl FileService {
    pub(super) fn new(chat: &AiChatService, slots: Arc<Semaphore>) -> Self {
        Self {
            store: FileStore::new(chat, slots),
            uploads: Mutex::new(HashMap::new()),
            picker: Arc::new(Semaphore::new(1)),
        }
    }

    pub(super) async fn recover(&self, data: &TeamState) -> AppResult<()> {
        self.store
            .recover(data.files.iter().map(|file| file.id.clone()).collect())
            .await
    }

    async fn upload(&self, room: &TeamRoom, id: &str) -> AppResult<Arc<Upload>> {
        self.uploads
            .lock()
            .await
            .get(id)
            .filter(|upload| upload.room_id == room.id && upload.generation == room.generation)
            .cloned()
            .ok_or_else(unavailable)
    }

    async fn close(&self, upload: Arc<Upload>, state: TaskState) -> AppResult<()> {
        upload.cancellation.cancel();
        let mut guard = upload.staged.lock().await;
        let result = if let Some(staged) = guard.take() {
            self.store.blocking(move || staged.close()).await
        } else {
            Ok(())
        };
        upload.finish(if result.is_ok() {
            state
        } else {
            TaskState::Failed
        });
        result
    }

    pub(super) async fn shutdown(&self) {
        let pending = std::mem::take(&mut *self.uploads.lock().await);
        for upload in pending.into_values() {
            if let Err(error) = self.close(upload, TaskState::Cancelled).await {
                tracing::warn!(code = %error.code, "Team upload cleanup deferred until recovery");
            }
        }
    }
}

impl TeamService {
    fn track_upload(&self, room: TeamRoom, staged: StagedUpload) -> Arc<Upload> {
        let task = self.0.registry.register("main", "ai_team_upload");
        self.0.registry.set_state(&task.id, TaskState::Running);
        let upload = Arc::new(Upload {
            id: task.id.clone(),
            registry: self.0.registry.clone(),
            finished: CancellationToken::new(),
            room_id: room.id,
            generation: room.generation,
            cancellation: task.cancellation.clone(),
            staged: Arc::new(Mutex::new(Some(staged))),
        });
        // A disappearing WebView cannot be relied on to send the final cancel command.
        let owner = Arc::downgrade(&self.0);
        let shutdown = self.0.shutdown.clone();
        let finished = upload.finished.clone();
        self.0.tracker.spawn(async move {
            tokio::select! {
                biased;
                _ = finished.cancelled() => return,
                _ = shutdown.cancelled() => {},
                _ = task.cancellation.cancelled() => {},
            }
            if let Some(owner) = owner.upgrade() {
                let pending = owner.files.uploads.lock().await.remove(&task.id);
                if let Some(pending) = pending
                    && let Err(error) = owner.files.close(pending, TaskState::Cancelled).await
                {
                    tracing::warn!(code = %error.code, "Team upload cleanup deferred until recovery");
                }
            }
        });
        upload
    }

    async fn current_file(&self, room_id: &str, generation: u32, id: &str) -> AppResult<TeamFile> {
        let live = self.live().await?.lock().await;
        let room = live.data.file_room(room_id, generation)?;
        live.data.room_file(room, id).cloned()
    }

    pub(super) async fn read_files(
        &self,
        room: &TeamRoom,
        ids: &[String],
    ) -> AppResult<Vec<TeamFile>> {
        let files = {
            let live = self.live().await?.lock().await;
            let current = live.data.file_room(&room.id, room.generation)?;
            ids.iter()
                .map(|id| live.data.room_file(current, id).cloned())
                .collect::<AppResult<Vec<_>>>()?
        };
        for file in &files {
            self.0.files.store.check(file).await?;
        }
        Ok(files)
    }

    pub(super) async fn preflight_files(&self, action: &TeamAction) -> AppResult<()> {
        match action {
            TeamAction::Send {
                id,
                room_id,
                file_ids,
                quote_file_id,
                generation,
                ..
            } if !file_ids.is_empty() || quote_file_id.is_some() => {
                let room = {
                    let live = self.live().await?.lock().await;
                    if live.data.turns.iter().any(|turn| &turn.id == id) {
                        return Ok(());
                    }
                    live.data.file_room(room_id, *generation)?.clone()
                };
                self.read_files(&room, file_ids).await?;
                if let Some(quoted) = quote_file_id {
                    self.read_files(&room, std::slice::from_ref(quoted)).await?;
                }
            }
            TeamAction::Retry { turn_id, .. } => {
                let turn = self.live().await?.lock().await.data.turn(turn_id)?.clone();
                self.run_files(&turn).await?;
            }
            _ => {}
        }
        Ok(())
    }

    pub(super) async fn run_files(&self, turn: &TeamTurn) -> AppResult<Vec<TeamFile>> {
        if turn.file_ids.is_empty() {
            return Ok(Vec::new());
        }
        let room = self
            .live()
            .await?
            .lock()
            .await
            .data
            .file_room(&turn.room_id, turn.generation)?
            .clone();
        self.read_files(&room, &turn.file_ids).await
    }

    pub(super) async fn cleanup_removed_files(&self, removed: Vec<TeamFile>) -> AppResult<()> {
        let stale = {
            let mut uploads = self.0.files.uploads.lock().await;
            let live = self.live().await?.lock().await;
            uploads
                .extract_if(|_, pending| {
                    live.data
                        .file_room(&pending.room_id, pending.generation)
                        .is_err()
                })
                .map(|(_, pending)| pending)
                .collect::<Vec<_>>()
        };
        for upload in stale {
            self.0.files.close(upload, TaskState::Cancelled).await?;
        }
        self.0.files.store.remove(removed).await
    }

    async fn publish_file(
        &self,
        room: TeamRoom,
        id: String,
        origin: FileOrigin,
        cancel: CancellationToken,
    ) -> AppResult<TeamFileResult> {
        self.publish_version(room, id, origin, cancel, None).await
    }

    async fn publish_version(
        &self,
        room: TeamRoom,
        id: String,
        origin: FileOrigin,
        cancel: CancellationToken,
        revision: Option<&ProjectRevision>,
    ) -> AppResult<TeamFileResult> {
        let store = &self.0.files.store;
        let report = match &origin {
            FileOrigin::Artifact(_, _, report) => Some(report.clone()),
            _ => None,
        };
        let file = store.prepare(room, id, origin, cancel.clone()).await?;
        let result = async {
            store.check(&file).await?;
            let mut live = self.live().await?.lock().await;
            let current = live.data.file_room(&file.room_id, file.generation)?;
            if cancel.is_cancelled() || !file.belongs_to(current) || self.0.shutdown.is_cancelled()
            {
                return Err(unavailable());
            }
            if let Some(revision) = revision {
                let turn = live.data.turn(&revision.turn_id)?;
                let (reference, digest) = revision.newest_first.first().ok_or_else(unavailable)?;
                if !live.data.can_recover_files(turn)
                    || file.artifact.as_ref() != Some(reference)
                    || !file.sha256.eq_ignore_ascii_case(digest)
                {
                    return Err(unavailable());
                }
                if let Some(existing) = live.data.known_artifact(current, reference) {
                    return Ok(existing.clone());
                }
                if !live.data.project_revisions(turn).contains(revision) {
                    return Err(unavailable());
                }
            }
            let mut next = live.data.clone();
            let version = next.register_file_version(current, &file, report.as_deref())?;
            if let Some(revision) = revision {
                for message in &mut next.messages {
                    if message.turn_id == revision.turn_id && message.file_ids.contains(&version.id)
                    {
                        message.file_ids.retain(|id| id != &revision.prior_file_id);
                    }
                }
            }
            if version.id != file.id {
                return Ok(version);
            }
            live.save(&self.0.repo, next).await?;
            Ok(version)
        }
        .await;
        if !result
            .as_ref()
            .is_ok_and(|published| published.id == file.id)
        {
            store.remove(vec![file]).await?;
        }
        result.map(|file| TeamFileResult::File { file })
    }

    pub(super) async fn save_response(
        &self,
        live: &mut Live,
        mut next: TeamState,
        turn_id: &str,
        index: Option<usize>,
        token: &CancellationToken,
    ) -> AppResult<()> {
        let turn = next.turn(turn_id)?;
        let Some((reference, job)) = index
            .and_then(|i| turn.jobs.get(i))
            .and_then(|job| next.missing_document(turn, job).map(|r| (r, job)))
        else {
            return live.save(&self.0.repo, next).await;
        };
        let room = next.file_room(&turn.room_id, turn.generation)?.clone();
        let report = job.report.clone();
        let store = &self.0.files.store;
        let file = store
            .prepare(
                room.clone(),
                Uuid::new_v4().to_string(),
                document_origin(reference, report.clone()),
                token.child_token(),
            )
            .await?;
        let saved = async {
            store.check(&file).await?;
            if token.is_cancelled() || self.0.shutdown.is_cancelled() {
                return Err(unavailable());
            }
            next.register_file_version(&room, &file, Some(&report))?;
            live.save(&self.0.repo, next).await
        }
        .await;
        if saved.is_err() {
            store.remove(vec![file]).await?;
        }
        saved
    }

    pub(super) async fn sync_turn_files(&self, turn_id: &str) -> AppResult<()> {
        let (room, calls, documents) = {
            let live = self.live().await?.lock().await;
            let turn = live.data.turn(turn_id)?;
            let calls = pending_deliveries(turn)
                .map(|(job, message, call_id)| {
                    (
                        message.conversation_id.clone(),
                        message.id.clone(),
                        call_id.to_string(),
                        job.report.clone(),
                    )
                })
                .collect::<Vec<_>>();
            let documents = turn
                .jobs
                .iter()
                .filter_map(|job| {
                    live.data
                        .missing_document(turn, job)
                        .map(|reference| (reference, job.report.clone()))
                })
                .collect::<Vec<_>>();
            if !live.data.can_recover_files(turn) {
                return Ok(());
            }
            let room = live.data.file_room(&turn.room_id, turn.generation)?.clone();
            (room, calls, documents)
        };
        for (reference, report) in documents {
            self.publish_file(
                room.clone(),
                Uuid::new_v4().to_string(),
                document_origin(reference, report),
                self.0.shutdown.child_token(),
            )
            .await?;
        }
        for (conversation_id, message_id, call_id, report) in calls {
            let host = self.0.chat.team_host().await?;
            let listing = host
                .agent_artifacts(conversation_id.clone(), message_id.clone(), call_id.clone())
                .await?;
            let paths = listing
                .files
                .iter()
                .chain(&listing.images)
                .collect::<Vec<_>>();
            let delivered = deliveries(&report, &paths);
            for path in &paths {
                if !delivered.contains(*path) {
                    continue;
                }
                let reference = TeamFileArtifact {
                    conversation_id: conversation_id.clone(),
                    message_id: message_id.clone(),
                    call_id: call_id.clone(),
                    path: (*path).clone(),
                };
                {
                    let live = self.live().await?.lock().await;
                    let current = live.data.file_room(&room.id, room.generation)?;
                    if live.data.artifact_removed(current, &reference)
                        || live.data.known_artifact(current, &reference).is_some()
                    {
                        continue;
                    }
                }
                let data = host
                    .agent_artifact_bytes(
                        conversation_id.clone(),
                        message_id.clone(),
                        call_id.clone(),
                        (*path).clone(),
                    )
                    .await?;
                self.publish_file(
                    room.clone(),
                    Uuid::new_v4().to_string(),
                    FileOrigin::Artifact(reference, data, report.clone()),
                    self.0.shutdown.child_token(),
                )
                .await?;
            }
            let mut live = self.live().await?.lock().await;
            let mut next = live.data.clone();
            let current = next.turn(turn_id)?;
            if next.can_recover_files(current)
                && pending_deliveries(current).any(|(_, m, _)| m.conversation_id == conversation_id)
            {
                next.turn_mut(turn_id)?
                    .indexed_artifact_runs
                    .push(conversation_id);
                live.save(&self.0.repo, next).await?;
            }
        }
        let revisions = {
            let live = self.live().await?.lock().await;
            let turn = live.data.turn(turn_id)?;
            if !live.data.can_recover_files(turn) {
                return Ok(());
            }
            live.data.project_revisions(turn)
        };
        for revision in revisions {
            let Some((reference, _)) = revision.newest_first.first() else {
                continue;
            };
            let host = self.0.chat.team_host().await?;
            let mut data = None;
            for pair in revision.newest_first.windows(2).rev() {
                let (step, after) = &pair[0];
                let path = step.path.clone();
                let before = pair[1].1.clone();
                let after = after.clone();
                data = host
                    .agent_diff(
                        step.conversation_id.clone(),
                        step.message_id.clone(),
                        step.call_id.clone(),
                        move |snapshot| snapshot.team_project_revision(&path, &before, &after),
                    )
                    .await?;
                if data.is_none() {
                    break;
                }
            }
            if let Some(data) = data {
                self.publish_version(
                    room.clone(),
                    Uuid::new_v4().to_string(),
                    FileOrigin::Artifact(reference.clone(), data, revision.report.clone()),
                    self.0.shutdown.child_token(),
                    Some(&revision),
                )
                .await?;
            }
        }
        Ok(())
    }

    async fn artifact_origin(
        &self,
        room: &TeamRoom,
        reference: TeamFileArtifact,
    ) -> AppResult<FileOrigin> {
        if reference.call_id.is_empty() {
            return Err(unavailable());
        }
        let report = {
            let live = self.live().await?.lock().await;
            if live.data.artifact_removed(room, &reference) {
                return Err(unavailable());
            }
            delivery(&live.data, room, &reference)
                .map(|(_, job)| job.report.clone())
                .ok_or_else(unavailable)?
        };
        let host = self.0.chat.team_host().await?;
        let listing = host
            .agent_artifacts(
                reference.conversation_id.clone(),
                reference.message_id.clone(),
                reference.call_id.clone(),
            )
            .await?;
        let paths = listing
            .files
            .iter()
            .chain(&listing.images)
            .collect::<Vec<_>>();
        if !deliveries(&report, &paths).contains(&reference.path) {
            return Err(unavailable());
        }
        let data = host
            .agent_artifact_bytes(
                reference.conversation_id.clone(),
                reference.message_id.clone(),
                reference.call_id.clone(),
                reference.path.clone(),
            )
            .await?;
        Ok(FileOrigin::Artifact(reference, data, report))
    }

    pub(crate) async fn file(&self, request: TeamFileRequest) -> AppResult<TeamFileResult> {
        use TeamFileAction::*;
        if self.0.shutdown.is_cancelled() {
            return Err(unavailable());
        }
        let room = self
            .live()
            .await?
            .lock()
            .await
            .data
            .file_room(&request.room_id, request.generation)?
            .clone();
        let files = &self.0.files;
        let store = &files.store;
        let new_id = || Uuid::new_v4().to_string();
        match request.action {
            Begin {
                relative_path,
                size,
            } => {
                let mut uploads = files.uploads.lock().await;
                if uploads.len() >= 4 {
                    return Err(AppErrorDto::new(
                        "ai.team_upload_busy",
                        "正在导入多个文件，请等当前文件完成后继续",
                    )
                    .retryable());
                }
                self.live()
                    .await?
                    .lock()
                    .await
                    .data
                    .file_room(&room.id, room.generation)?;
                if self.0.shutdown.is_cancelled() {
                    return Err(unavailable());
                }
                let staged = store.begin(&room, relative_path, size).await?;
                let upload = self.track_upload(room, staged);
                let upload_id = upload.id.clone();
                uploads.insert(upload_id.clone(), upload);
                Ok(TeamFileResult::Upload {
                    upload_id,
                    offset: 0,
                })
            }
            Append {
                upload_id,
                offset,
                data_base64,
            } => {
                let upload = files.upload(&room, &upload_id).await?;
                let mut guard = upload.staged.clone().lock_owned().await;
                if upload.cancellation.is_cancelled() {
                    return Err(unavailable());
                }
                let result = store
                    .blocking(move || {
                        let temp = guard.as_mut().ok_or_else(unavailable)?;
                        temp.append(offset, data_base64)?;
                        Ok(temp.offset)
                    })
                    .await;
                match result {
                    Ok(offset) => Ok(TeamFileResult::Upload { upload_id, offset }),
                    Err(error) => {
                        files.uploads.lock().await.remove(&upload_id);
                        files.close(upload, TaskState::Failed).await?;
                        Err(error)
                    }
                }
            }
            Finish { upload_id } => {
                let Ok(upload) = files.upload(&room, &upload_id).await else {
                    let file = self
                        .current_file(&room.id, room.generation, &upload_id)
                        .await?;
                    store.check(&file).await?;
                    return Ok(TeamFileResult::File { file });
                };
                let mut finishing = upload.staged.lock().await;
                let staged = finishing.take().ok_or_else(unavailable)?;
                let result = self
                    .publish_file(
                        room,
                        upload_id.clone(),
                        FileOrigin::Upload(staged),
                        upload.cancellation.clone(),
                    )
                    .await;
                upload.finish(if result.is_ok() {
                    TaskState::Completed
                } else if upload.cancellation.is_cancelled() {
                    TaskState::Cancelled
                } else {
                    TaskState::Failed
                });
                drop(finishing);
                files.uploads.lock().await.remove(&upload_id);
                result
            }
            Cancel { upload_id } => {
                if let Ok(upload) = files.upload(&room, &upload_id).await {
                    files.uploads.lock().await.remove(&upload_id);
                    files.close(upload, TaskState::Cancelled).await?;
                }
                Ok(TeamFileResult::Done)
            }
            ListProject {
                relative_path,
                after,
            } => {
                let result = store
                    .list_project(&room, relative_path, after, self.0.shutdown.child_token())
                    .await?;
                let live = self.live().await?.lock().await;
                let current = live.data.file_room(&room.id, room.generation)?;
                if current.project_id != room.project_id {
                    return Err(unavailable());
                }
                Ok(result)
            }
            Project { relative_path } => {
                self.publish_file(
                    room,
                    new_id(),
                    FileOrigin::Project(relative_path),
                    self.0.shutdown.child_token(),
                )
                .await
            }
            Artifact {
                conversation_id,
                message_id,
                call_id,
                path,
            } => {
                let origin = self
                    .artifact_origin(
                        &room,
                        TeamFileArtifact {
                            conversation_id,
                            message_id,
                            call_id,
                            path,
                        },
                    )
                    .await?;
                self.publish_file(room, new_id(), origin, self.0.shutdown.child_token())
                    .await
            }
            Read { ref file_id, .. } | Preview { ref file_id } => {
                let file = self
                    .current_file(&room.id, room.generation, file_id)
                    .await?;
                let result = if let Read { offset, .. } = request.action {
                    store.read(&file, offset).await?
                } else {
                    let text = if file.preview == TeamFilePreview::Text {
                        match store.body(&file, self.0.shutdown.child_token()).await? {
                            TeamFileBody::Text(content) => Some(content),
                            _ => return Err(changed()),
                        }
                    } else {
                        store.check(&file).await?;
                        None
                    };
                    TeamFileResult::Preview {
                        text,
                        reason: file.reason,
                    }
                };
                self.current_file(&room.id, room.generation, file_id)
                    .await?;
                Ok(result)
            }
            Remove { file_id } => {
                let version = {
                    let mut live = self.live().await?.lock().await;
                    let current = live.data.file_room(&room.id, room.generation)?;
                    let mut next = live.data.clone();
                    let version = next.remove_file_version(current, &file_id)?;
                    live.save(&self.0.repo, next).await?;
                    for turn in &live.data.turns {
                        if turn.file_ids.contains(&file_id)
                            && let Some((cancel, _)) = live.running.get(&turn.id)
                        {
                            cancel.cancel();
                        }
                    }
                    version
                };
                store.remove(vec![version]).await?;
                Ok(TeamFileResult::Done)
            }
            Download { .. } => Err(invalid("另存文件需要使用桌面窗口")),
        }
    }

    pub(crate) async fn download_file<R: tauri::Runtime>(
        &self,
        window: &tauri::Window<R>,
        room_id: &str,
        generation: u32,
        id: &str,
    ) -> AppResult<TeamFileResult> {
        let file = self.current_file(room_id, generation, id).await?;
        let files = &self.0.files;
        files.store.check(&file).await?;
        let permit =
            files.picker.clone().try_acquire_owned().map_err(|_| {
                AppErrorDto::new("ai.team_file_picker_busy", "已有群文件另存窗口打开")
            })?;
        let (send, receive) = tokio::sync::oneshot::channel();
        window
            .dialog()
            .file()
            .set_parent(window)
            .set_title("另存群文件")
            .set_file_name(&file.name)
            .save_file(move |selected| {
                let _permit = permit;
                let _ = send.send(selected);
            });
        let selected = tokio::select! {
            selected = receive => selected.map_err(|_| unavailable())?,
            _ = self.0.shutdown.cancelled() => return Err(unavailable()),
        };
        let Some(selected) = selected else {
            return Ok(TeamFileResult::Saved { saved: false });
        };
        let target = selected.into_path().map_err(|_| unavailable())?;
        let file = self.current_file(room_id, generation, id).await?;
        let temp = files
            .store
            .stage_download(&file, target.clone(), self.0.shutdown.child_token())
            .await?;
        let file = self.current_file(room_id, generation, id).await?;
        files.store.check(&file).await?;
        if self.0.shutdown.is_cancelled() {
            return Err(unavailable());
        }
        files.store.publish_download(temp, target).await?;
        Ok(TeamFileResult::Saved { saved: true })
    }
}
