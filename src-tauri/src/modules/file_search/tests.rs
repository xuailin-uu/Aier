use super::*;
use std::{fs, path::PathBuf};

fn build(root: &Path) -> Index {
    let mut index = Index::new(root.into(), root.join(".cache"), 256 * 1024 * 1024);
    let mut pending = vec![root.to_owned()];
    while let Some(path) = pending.pop() {
        pending.extend(index.refresh(&path, &|| false).unwrap());
    }
    index
}
fn request(query: &str) -> FileSearchRequest {
    FileSearchRequest {
        query: query.into(),
        drive_ids: vec![],
        file_type: None,
        match_case: false,
        regex: false,
        limit: 256,
        offset: 0,
    }
}
fn lookup(index: &Index, term: &str) -> Vec<PathBuf> {
    let mut page = Page::default();
    Query::parse(term, false, false, None)
        .unwrap()
        .append(index, 0, 256, &mut page, &|| false)
        .unwrap();
    page.hits.into_iter().map(|r| r.path).collect()
}

#[test]
fn filename_filters_pinyin_and_cross_volume_paging() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    for name in ["年度报告.PDF", "Example.rs", "example.md"] {
        fs::write(root.join(name), "x").unwrap();
    }
    fs::create_dir(root.join("folder")).unwrap();
    let index = build(root);
    for term in [
        "ndbg",
        "niandubaogao",
        "年度 报告",
        "ext:pdf",
        "folder:fold",
        "*.rs",
    ] {
        assert_eq!(lookup(&index, term).len(), 1, "{term}");
    }
    assert!(Query::parse("size:>1mb", false, false, None).is_err());
    let volumes = vec![
        ("C".into(), Arc::new(RwLock::new(index))),
        ("D".into(), Arc::new(RwLock::new(build(root)))),
    ];
    let mut req = request("example");
    req.limit = 1;
    req.offset = 2;
    let page = native(&req, &volumes, false, &|| false).unwrap();
    assert_eq!(page.total_count, 4);
    assert_eq!(page.items[0].drive_id, "D");
    assert!(page.has_more);
    req.match_case = true;
    req.offset = 0;
    req.regex = true;
    req.query = r"^Example\.rs$".into();
    assert_eq!(
        native(&req, &volumes, true, &|| false).unwrap().total_count,
        2
    );
    assert!(native(&req, &volumes, false, &|| true).is_err());
    req.query = "[".into();
    assert!(native(&req, &volumes, false, &|| false).is_err());
}

#[test]
fn checkpoint_validation_and_cancellation_preserve_previous_snapshot() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    fs::write(root.join("one.txt"), "x").unwrap();
    let index = build(root);
    let cache = root.join(".cache");
    let path = cache.join("test.idx");
    index.save(&path, "v1", &|| false).unwrap();
    assert!(index.save(&path, "v1", &|| true).is_err());
    let load = |id| Index::new(root.into(), cache.clone(), 1024 * 1024).load(&path, id, &|| false);
    assert_eq!(lookup(&load("v1").unwrap(), "one").len(), 1);
    assert!(load("wrong-volume").is_err());
    let mut content = fs::read(&path).unwrap();
    *content.last_mut().unwrap() ^= 1;
    fs::write(&path, content).unwrap();
    assert!(load("v1").is_err());
    assert_eq!(build(root).len(), 1);
}

#[test]
fn moved_and_removed_subtrees_and_bounds() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    fs::create_dir(root.join("old")).unwrap();
    fs::write(root.join("old/item"), "").unwrap();
    let mut index = build(root);
    fs::rename(root.join("old"), root.join("new")).unwrap();
    for path in index.refresh(root, &|| false).unwrap() {
        index.refresh(&path, &|| false).unwrap();
    }
    assert_eq!(lookup(&index, "item"), vec![root.join("new/item")]);
    assert!(index.refresh(&root.join(".."), &|| false).is_err());
    assert!(
        Index::new(root.into(), root.join(".cache"), 1)
            .refresh(root, &|| false)
            .is_err()
    );
    assert!(index.refresh(root, &|| true).is_err());
    fs::remove_file(root.join("new/item")).unwrap();
    index.refresh(&root.join("new"), &|| false).unwrap();
    assert!(lookup(&index, "item").is_empty());
}

#[cfg(windows)]
#[test]
fn windows_change_notifications() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    let mut watch = toolbox_file_index::Watch::new(root).unwrap();
    let mut index = build(root);
    for action in 0..3 {
        match action {
            0 => fs::write(root.join("item-a"), "x").unwrap(),
            1 => fs::rename(root.join("item-a"), root.join("item-b")).unwrap(),
            _ => fs::remove_file(root.join("item-b")).unwrap(),
        }
        let at = Instant::now();
        loop {
            let dirs = watch.poll(&root.join(".cache")).unwrap();
            if dirs.contains(root) {
                index.refresh(root, &|| false).unwrap();
                break;
            }
            assert!(at.elapsed().as_secs() < 5);
            std::thread::sleep(std::time::Duration::from_millis(20));
        }
        assert_eq!(lookup(&index, "item-a").len(), usize::from(action == 0));
        assert_eq!(lookup(&index, "item-b").len(), usize::from(action == 1));
    }
}

#[cfg(windows)]
#[test]
#[ignore = "Isolated named Everything instance and generated corpus required"]
fn compare_native_everything() {
    use crate::infrastructure::platform::windows::everything::{SearchOptions, search};
    use serde_json::json;
    let base = PathBuf::from(std::env::var_os("TOOLBOX_INDEX_BENCH").unwrap());
    assert!(base.starts_with(r"D:\DeveloperToolbox"));
    let root = base.join("corpus");
    let path = base.join("native.idx");
    let start = Instant::now();
    let index = build(&root);
    let build_ms = start.elapsed().as_secs_f64() * 1000.;
    assert_eq!(index.len(), 100500);
    assert_eq!(index.missed(), 0);
    let start = Instant::now();
    index.save(&path, "bench", &|| false).unwrap();
    let save_ms = start.elapsed().as_secs_f64() * 1000.;
    drop(index);
    let start = Instant::now();
    let index = Index::new(root.clone(), root.join(".cache"), 256 * 1024 * 1024)
        .load(&path, "bench", &|| false)
        .unwrap();
    let load_ms = start.elapsed().as_secs_f64() * 1000.;
    let volumes = vec![("D".into(), Arc::new(RwLock::new(index)))];
    let cases = [
        ("project-", 500),
        ("package.json", 500),
        ("年度报告", 19500),
        ("widget-", 20000),
        ("module-", 40000),
        ("readme-0460-002", 1),
        ("no-match-zzzz", 0),
        ("ext:pdf", 19500),
    ];
    let mut stats = vec![];
    for (term, count) in cases {
        let req = request(term);
        let local = || native(&req, &volumes, false, &|| false).unwrap();
        let remote = || search(term, 0, 256, SearchOptions::default()).unwrap();
        let mut samples = vec![];
        for pass in 0..12 {
            let begin = Instant::now();
            let (a, b, local_us, remote_us) = if pass % 2 == 0 {
                let a = local();
                let l = begin.elapsed().as_micros();
                let time = Instant::now();
                let b = remote();
                (a, b, l, time.elapsed().as_micros())
            } else {
                let b = remote();
                let e = begin.elapsed().as_micros();
                let time = Instant::now();
                let a = local();
                (a, b, time.elapsed().as_micros(), e)
            };
            assert_eq!(a.total_count, count, "native {term}");
            assert_eq!(b.total_count, count, "Everything {term}");
            assert_eq!(a.items.len(), b.results.len());
            assert!(
                b.results
                    .iter()
                    .all(|item| Path::new(&item.display_path).starts_with(&root))
            );
            if pass > 0 {
                samples.push([
                    local_us,
                    remote_us,
                    crate::infrastructure::platform::windows::everything::QUERY_US.get(),
                ]);
            }
        }
        let mut paths = std::collections::BTreeSet::new();
        let mut other = std::collections::BTreeSet::new();
        for offset in (0..count).step_by(256) {
            let mut q = request(term);
            q.offset = offset;
            paths.extend(
                native(&q, &volumes, false, &|| false)
                    .unwrap()
                    .items
                    .into_iter()
                    .map(|r| r.display_path),
            );
            other.extend(
                search(term, offset as u32, 256, SearchOptions::default())
                    .unwrap()
                    .results
                    .into_iter()
                    .map(|r| r.display_path),
            );
        }
        assert_eq!(paths.len() as u64, count);
        assert!(paths == other, "path mismatch: {term}");
        stats.push(json!({"query":term,"hits":count,"samples_us":samples}));
    }
    let report = json!({"native_build_ms":build_ms,"native_save_ms":save_ms,"native_reload_ms":load_ms,
        "native_bytes":fs::metadata(path).unwrap().len(),"queries":stats});
    fs::write(
        base.join("run.json"),
        serde_json::to_vec_pretty(&report).unwrap(),
    )
    .unwrap();
}
