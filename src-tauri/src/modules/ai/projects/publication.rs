use super::{
    AppErrorDto, AppResult, File, ProjectRun, PublishedDirectories, SNAPSHOT_ENTRY_BUDGET,
    WritebackBudget, blocking,
};
use crate::modules::ai::task_writeback::{Change, Entry};
use std::{
    collections::{BTreeMap, BTreeSet},
    sync::Arc,
};
use tokio::sync::{OwnedMutexGuard, OwnedSemaphorePermit, Semaphore};

type Parents = BTreeMap<String, Option<String>>;

pub(super) struct CreatedDirectory {
    source: String,
    root: String,
    identity: String,
}

impl PublishedDirectories {
    fn remember(&mut self, path: String, created: CreatedDirectory) {
        if self.created.len() == SNAPSHOT_ENTRY_BUDGET && !self.created.contains_key(&path) {
            self.created.pop_first();
        }
        self.created.insert(path, created);
    }
}

pub(in crate::modules::ai) struct Publication {
    run: Arc<ProjectRun>,
    _writing: OwnedSemaphorePermit,
    team: Option<OwnedMutexGuard<PublishedDirectories>>,
}

fn implicit_parents(changes: &[Change]) -> BTreeSet<String> {
    let mut parents = BTreeSet::new();
    for file in changes {
        if file.before.is_some()
            || !matches!(file.after, Some(Entry::File(_)))
            || file.moved_from.is_some()
            || file.copied_from.is_some()
            || !file.path.starts_with("/project/")
        {
            continue;
        }
        let mut path = file.path.as_str();
        while let Some((parent, _)) = path.rsplit_once('/') {
            if parent == "/project" || !parents.insert(parent.to_owned()) {
                break;
            }
            path = parent;
        }
    }
    parents
}

impl super::Directory {
    fn into_leaf_pin(mut self) -> AppResult<File> {
        self._ancestors.pop().ok_or_else(super::invalid_directory)
    }
}

impl ProjectRun {
    pub(in crate::modules::ai) fn bind_publication(
        &mut self,
        gate: Option<Arc<tokio::sync::Mutex<PublishedDirectories>>>,
        source: Option<String>,
    ) -> AppResult<()> {
        self.team_source = match source {
            Some(id) if gate.is_some() && !id.is_empty() => Some((id, self.root.identity()?)),
            _ => None,
        };
        self.team_publication = gate;
        Ok(())
    }

    pub(in crate::modules::ai) async fn publication(
        self: &Arc<Self>,
        budget: &WritebackBudget,
    ) -> AppResult<Publication> {
        let writing = self
            .write_slot
            .clone()
            .try_acquire_owned()
            .map_err(|_| AppErrorDto::new("ai.agent_busy", "项目写回正在进行"))?;
        let team = match &self.team_publication {
            Some(gate) => Some(budget.publication(gate.clone()).await?),
            None => None,
        };
        Ok(Publication {
            run: self.clone(),
            _writing: writing,
            team,
        })
    }

    fn check_parents(
        &self,
        parents: &mut Parents,
        files: &[Change],
        budget: &WritebackBudget,
    ) -> AppResult<Vec<File>> {
        let removed: BTreeSet<_> = files
            .iter()
            .filter(|c| c.before == Some(Entry::Directory))
            .map(|c| c.path.as_str())
            .collect();
        let mut pinned = Vec::new();
        for (path, expected) in parents.iter() {
            budget.check()?;
            let dir = self.open_parent(path)?;
            if dir.as_ref().map(|d| d.identity()).transpose()?.as_ref() != expected.as_ref() {
                let reason = if expected.is_some() {
                    "预期原父目录，实际已删除或替换"
                } else {
                    "预期父目录不存在，实际已创建，缺少有效的同轮创建记录"
                };
                return Err(AppErrorDto::new(
                    "ai.task_writeback_conflict",
                    format!("写回冲突 {path}：{reason}"),
                ));
            }
            if let Some(dir) = dir
                && !removed.contains(path.as_str())
            {
                pinned.push(dir.into_leaf_pin()?);
            }
        }
        parents.retain(|path, id| id.is_some() && !removed.contains(path.as_str()));
        Ok(pinned)
    }
}

impl Publication {
    pub(in crate::modules::ai) fn reconcile(
        &self,
        changes: &mut Vec<Change>,
        parents: &mut Parents,
    ) {
        let (Some(gate), Some((source, root))) = (&self.team, &self.run.team_source) else {
            return;
        };
        if gate.created.is_empty() || !self.run.writable_mount("project") {
            return;
        }
        let implicit = implicit_parents(changes);
        changes.retain(|change| {
            if change.before.is_some()
                || change.after != Some(Entry::Directory)
                || !implicit.contains(&change.path)
                || parents.get(&change.path).is_some_and(Option::is_some)
            {
                return true;
            }
            let Some(created) = gate.created.get(&change.path) else {
                return true;
            };
            if &created.source != source || &created.root != root {
                return true;
            }
            parents.insert(change.path.clone(), Some(created.identity.clone()));
            false
        });
    }

    pub(in crate::modules::ai) async fn commit(
        mut self,
        slots: Arc<Semaphore>,
        files: Vec<Change>,
        mut parents: Parents,
        budget: WritebackBudget,
    ) -> AppResult<Parents> {
        blocking(slots, move || {
            // Move the whole lease to the blocking worker. A cancelled caller must
            // not unlock the project while a write or its rollback is in progress.
            let run = &self.run;
            run.validate_managed_rules(&files)?;
            let _pins = run.check_parents(&mut parents, &files, &budget)?;
            let created = run.commit_checked(&files, &parents, &budget)?;
            if let (Some(gate), Some((source, root))) = (&mut self.team, &run.team_source) {
                for change in &files {
                    if change.before == Some(Entry::Directory) {
                        gate.created.remove(&change.path);
                    }
                }
                if !created.is_empty() {
                    let implicit = implicit_parents(&files);
                    for (path, identity) in &created {
                        if !implicit.contains(path) {
                            continue;
                        }
                        gate.remember(
                            path.clone(),
                            CreatedDirectory {
                                source: source.clone(),
                                root: root.clone(),
                                identity: identity.clone(),
                            },
                        );
                    }
                }
            }
            parents.extend(created.into_iter().map(|(path, id)| (path, Some(id))));
            drop(self);
            Ok(parents)
        })
        .await
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::modules::ai::projects::Selection;

    #[tokio::test]
    async fn f2_evicted_or_expired_directory_receipts_cannot_authorize_an_existing_parent() {
        let root = tempfile::tempdir().unwrap();
        let scratch = tempfile::tempdir().unwrap();
        let id = Selection::open_project(root.path()).unwrap().identity;
        let mut run = ProjectRun::open_selected(root.path(), &id, scratch.path()).unwrap();
        let gate = Arc::new(tokio::sync::Mutex::new(PublishedDirectories::default()));
        run.bind_publication(Some(gate.clone()), Some("team".into()))
            .unwrap();
        let run = Arc::new(run);
        let parent = "/project/a";
        std::fs::create_dir(root.path().join("a")).unwrap();
        let identity = run.parent_identity(parent).unwrap().unwrap();
        let mut receipts = gate.lock().await;
        let proof = || CreatedDirectory {
            source: "team".into(),
            root: id.clone(),
            identity: identity.clone(),
        };
        receipts.remember(parent.into(), proof());
        for i in 0..SNAPSHOT_ENTRY_BUDGET {
            receipts.remember(format!("/project/b{i}"), proof());
        }
        assert_eq!(receipts.created.len(), SNAPSHOT_ENTRY_BUDGET);
        drop(receipts);
        let dir = Change {
            path: parent.into(),
            before: None,
            after: Some(Entry::Directory),
            copied_from: None,
            moved_from: None,
            bytes: vec![],
        };
        let file = Change {
            path: format!("{parent}/test"),
            after: Some(Entry::File("unreachable".into())),
            ..dir.clone()
        };
        let mut changes = vec![dir, file];
        let mut parents = Parents::from([(parent.into(), None)]);
        let budget = WritebackBudget::new(Default::default());
        let publication = run.publication(&budget).await.unwrap();
        publication.reconcile(&mut changes, &mut parents);
        let error = publication
            .commit(Arc::new(Semaphore::new(1)), changes, parents, budget)
            .await
            .unwrap_err();
        assert_eq!(error.code, "ai.task_writeback_conflict");
        assert!(error.message.contains(parent));
        assert!(!root.path().join("a/test").exists());
        drop(run);
        let weak = Arc::downgrade(&gate);
        drop(gate);
        assert!(weak.upgrade().is_none());
    }
}
