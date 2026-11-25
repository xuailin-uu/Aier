//! Candidates for the host-owned NTFS verification transaction.
use serde::{Deserialize, Serialize};
#[derive(Clone, Serialize, Deserialize)]
pub(crate) struct Change {
    #[serde(skip)]
    pub mount: String,
    pub path: String,
    pub baseline: Option<String>,
    pub candidate: String,
    #[serde(skip)]
    pub text: String,
}
#[cfg(test)]
mod tests {
    use super::*;
    use crate::infrastructure::platform::windows::ai_project_files::commit_candidates;
    use sha2::{Digest, Sha256};
    use tokio_util::sync::CancellationToken;
    fn change(path: &str, old: Option<&str>, new: &str) -> Change {
        Change {
            mount: "project".into(),
            path: path.into(),
            baseline: old.map(|s| format!("{:x}", Sha256::digest(s.as_bytes()))),
            candidate: format!("{:x}", Sha256::digest(new.as_bytes())),
            text: new.into(),
        }
    }
    #[test]
    fn ntfs_verifies_existing_and_new_targets_and_rolls_back_as_a_set() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path();
        let token = CancellationToken::new();
        std::fs::write(path.join("a.py"), "before").unwrap();
        std::fs::write(path.join("other"), "untouched").unwrap();
        let changes = [
            change("a.py", Some("before"), "after"),
            change("b.py", None, "new"),
        ];
        // A late occupant at the second target rolls back the first staged write.
        std::fs::write(path.join("b.py"), "external").unwrap();
        assert!(commit_candidates(&changes, path, &token).is_err());
        assert_eq!(std::fs::read(path.join("a.py")).unwrap(), b"before");
        assert_eq!(std::fs::read(path.join("b.py")).unwrap(), b"external");
        let changes = [
            change("a.py", Some("before"), "after"),
            change("nested/deep/new.py", None, "new"),
        ];
        let stop = CancellationToken::new();
        stop.cancel();
        assert!(commit_candidates(&changes, path, &stop).is_err());
        assert!(!path.join("nested/deep/new.py").exists());
        commit_candidates(&changes, path, &token).unwrap();
        assert_eq!(std::fs::read(path.join("a.py")).unwrap(), b"after");
        assert_eq!(
            std::fs::read(path.join("nested/deep/new.py")).unwrap(),
            b"new"
        );
        assert_eq!(std::fs::read(path.join("other")).unwrap(), b"untouched");
        assert!(commit_candidates(&changes, path, &token).is_err());
    }
}
