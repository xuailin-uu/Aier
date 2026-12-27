// Compiled into an isolated copy of toolbox-file-index only. The paths below
// are labels. A zero-hit page size counts all matches without reading a disk.
#[cfg(test)]
#[test]
#[ignore]
fn residency_index_corpus() {
    use std::time::{Duration, Instant};
    let root = std::path::PathBuf::from("synthetic");
    let mut index = Index::new(root.clone(), root.join(".excluded"), 1024 * 1024 * 1024);
    println!("PROBE baseline");
    std::thread::sleep(Duration::from_millis(450));
    let started = Instant::now();
    for project in 0..2500 {
        let mut rows = Vec::new();
        for i in 0..200 {
            let name = match i {
                0 => String::from("package.json"),
                _ if i % 5 == 0 => format!("年度报告-{project:04}-{i:03}.pdf"),
                _ if i % 5 == 1 => format!("widget-{i:03}.tsx"),
                _ if i % 5 == 2 => format!("ReadMe-{project:04}-{i:03}.md"),
                _ => format!("module-{project:04}-{i:03}.rs"),
            };
            rows.push(Row::new(index.intern(&name).unwrap(), false));
        }
        index.replace(root.join(format!("project-{project:04}")), rows).unwrap();
    }
    let build_us = started.elapsed().as_micros();
    assert_eq!(index.len(), 500_000);
    assert_eq!(index.directory_count(), 2500);
    println!("PROBE indexed {build_us} {} {}", index.len(), index.estimated_bytes());
    std::hint::black_box(&index);
    std::thread::sleep(Duration::from_millis(650));
    let mut timings = Vec::new();
    for (term, case, regex, expected) in [
        ("module", false, false, 200_000),
        ("widget", false, false, 100_000),
        ("readme", false, false, 100_000),
        ("ReadMe", true, false, 100_000),
        ("niandubaogao", false, false, 97_500),
        ("ndbg", false, false, 97_500),
        ("年度报告", false, false, 97_500),
        (r"^package\.json$", true, true, 2500),
        ("not-in-this-index", false, false, 0),
    ] {
        let query = Query::parse(term, case, regex, None).unwrap();
        let start = Instant::now();
        for _ in 0..3 {
            let mut page = Page::default();
            query.append(&index, 0, 0, &mut page, &|| false).unwrap();
            assert_eq!(page.total, expected, "unexpected count for {term}");
            assert!(page.hits.is_empty());
        }
        timings.push(start.elapsed().as_micros());
    }
    println!("PROBE queries {timings:?}");
    drop(index);
    println!("PROBE released");
    std::thread::sleep(Duration::from_millis(450));
}

