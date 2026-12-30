use super::*;

const MANIFEST: &str = "/work/team-handoff.json";

impl Sandbox {
    pub(in crate::modules::ai) fn offer_team_candidates(&mut self, runs: Vec<String>) {
        self.candidate_runs = runs;
    }

    pub(super) async fn attach_handoff(
        &self,
        scope: &Scope<'_>,
        mut fresh: Snapshot,
    ) -> AppResult<Snapshot> {
        if self.candidate_runs.is_empty() || scope.project.is_none() {
            return Ok(fresh);
        }
        let prior = scope
            .store
            .team_handoff_receipts(&self.candidate_runs)
            .await?;
        projects::blocking(scope.slots.clone(), move || {
            let manifest = match prior {
                None => json!({"files":[]}),
                Some((run, rows)) => offer(&mut fresh, &run, rows)?,
            };
            if fresh
                .files
                .insert(MANIFEST.into(), STANDARD.encode(manifest.to_string()))
                .is_some()
            {
                return Err(invalid());
            }
            Ok(fresh)
        })
        .await
    }
}

fn offer(fresh: &mut Snapshot, run: &str, rows: Vec<(String, String)>) -> AppResult<Value> {
    let mut old = Sandbox::default();
    let mut rows = rows.into_iter();
    let Some((name, data)) = rows.next() else {
        return Err(invalid());
    };
    if name != "sandbox.origin" {
        return Err(invalid());
    }
    old.load_origin(serde_json::from_str(&data).map_err(|_| invalid())?)?;
    for (name, data) in rows {
        old.replay_receipt(&name, &data)?;
    }
    let mut offers = Vec::new();
    if old.is_staging() {
        let current = project_tree(&fresh.files, &fresh.layout)?;
        let candidates = project_tree(&old.files, &old.layout)?;
        for (path, data) in old.files.iter().filter(|(path, _)| project_file(path)) {
            let Some(Entry::File(hash)) = candidates.get(path) else {
                return Err(invalid());
            };
            let baseline = old.baseline.get(path);
            if baseline == candidates.get(path) {
                continue;
            }
            path_scope(path)?;
            let disk = current.get(path);
            let state = if fresh.catalog.contains_key(path) || old.pending_merges.contains_key(path)
            {
                "review"
            } else if disk == candidates.get(path) {
                "identical"
            } else if disk == baseline && (baseline.is_some() || !fresh.listing_truncated) {
                "ready"
            } else {
                "conflict"
            };
            let mut entry = json!({"path":path,"status":state,"sha256":hash,
                "base":baseline,"observed":disk,"bytes":decode(data)?.len()});
            if state != "identical" {
                let source = format!("/work/team-handoff/{hash}");
                if fresh.files.get(&source).is_some_and(|found| found != data) {
                    return Err(invalid());
                }
                fresh.files.insert(source.clone(), data.clone());
                entry["source"] = json!(source);
            }
            offers.push(entry);
        }
    }
    Ok(
        json!({"run":run,"files":offers,"partial":fresh.partial,"listingTruncated":fresh.listing_truncated}),
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    fn history() -> Vec<(String, String)> {
        let mut original = Snapshot::default();
        original
            .files
            .insert("/project/a.rs".into(), STANDARD.encode("old"));
        original
            .files
            .insert("/project/keep.rs".into(), STANDARD.encode("same"));
        let mut staged = Record {
            staging: Some(true),
            ..Default::default()
        };
        for (path, data) in [
            ("/project/a.rs", "new"),
            ("/project/z.rs", "added"),
            ("/work/jdk/bin/java", "private-tool"),
            ("/external/key", "outside"),
        ] {
            staged
                .delta
                .insert(path.into(), Some(STANDARD.encode(data)));
        }
        vec![
            (
                "sandbox.origin".into(),
                serde_json::to_string(&original).unwrap(),
            ),
            (
                "sandbox.change".into(),
                serde_json::to_string(&staged).unwrap(),
            ),
        ]
    }
    #[test]
    fn offers_only_project_candidates_without_touching_the_live_snapshot() {
        for (value, status) in [
            ("old", "ready"),
            ("new", "identical"),
            ("local", "conflict"),
        ] {
            let mut fresh = Snapshot::default();
            fresh
                .files
                .insert("/project/a.rs".into(), STANDARD.encode(value));
            let result = offer(&mut fresh, "previous", history()).unwrap();
            assert_eq!(result["files"].as_array().unwrap().len(), 2);
            assert_eq!(fresh.files["/project/a.rs"], STANDARD.encode(value));
            assert!(!fresh.files.contains_key("/project/z.rs"));
            let first = &result["files"][0];
            assert_eq!(first["status"], status);
            assert_eq!(first["sha256"], digest(b"new"));
            assert_eq!(result["files"][1]["status"], "ready");
            if status == "identical" {
                assert!(first.get("source").is_none());
            } else {
                assert_eq!(
                    fresh.files[first["source"].as_str().unwrap()],
                    STANDARD.encode("new")
                );
            }
            for secret in ["outside", "private-tool"] {
                assert!(
                    !fresh
                        .files
                        .values()
                        .any(|data| data == &STANDARD.encode(secret))
                );
            }
        }
    }

    #[test]
    fn incomplete_or_already_published_receipts_are_never_staged_again() {
        let mut fresh = Snapshot::default();
        let mut rows = history();
        rows.push((
            "sandbox.change".into(),
            serde_json::to_string(&Record {
                staging: Some(false),
                ..Default::default()
            })
            .unwrap(),
        ));
        assert_eq!(
            offer(&mut fresh, "prior", rows).unwrap()["files"],
            json!([])
        );
        let mut invalid = history();
        invalid[1].1 = "broken".into();
        assert!(offer(&mut fresh, "prior", invalid).is_err());
        assert!(fresh.files.is_empty());
        fresh.listing_truncated = true;
        assert_ne!(
            offer(&mut fresh, "prior", history()).unwrap()["files"][1]["status"],
            "ready"
        );
    }

    #[test]
    #[ignore = "uses a local, confirmed candidate journal and its expected file digests"]
    fn team_handoff_replays_confirmed_files_only_against_an_isolated_baseline() {
        #[derive(Deserialize)]
        struct Fixture {
            run: String,
            rows: Vec<(String, String)>,
            expected: BTreeMap<String, String>,
        }
        let path = std::env::var_os("TOOLBOX_TEAM_HANDOFF_FIXTURE").unwrap();
        let fixture: Fixture = serde_json::from_slice(&std::fs::read(path).unwrap()).unwrap();
        let mut fresh: Snapshot = serde_json::from_str(&fixture.rows[0].1).unwrap();
        let project = fresh.files.clone();
        let manifest = offer(&mut fresh, &fixture.run, fixture.rows).unwrap();
        assert!(!fixture.expected.is_empty());
        for (name, digest) in fixture.expected {
            let entry = manifest["files"]
                .as_array()
                .unwrap()
                .iter()
                .find(|entry| entry["path"] == name)
                .unwrap();
            assert_eq!(entry["sha256"], digest);
            assert_eq!(entry["status"], "ready");
            assert_eq!(
                super::digest(&decode(&fresh.files[entry["source"].as_str().unwrap()]).unwrap()),
                digest
            );
            assert_eq!(project[&name], fresh.files[&name]);
        }
        println!("{}", manifest);
    }
}
