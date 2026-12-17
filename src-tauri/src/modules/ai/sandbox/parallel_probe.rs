//! Isolated NTFS benchmark for the native read_batch path. Invoke one width and
//! one workload per test process to avoid sharing the allocator between samples.
#[cfg(windows)]
use super::*;
use std::sync::atomic::{AtomicUsize, Ordering::Relaxed};
#[cfg(windows)]
use std::time::{Duration, Instant};

#[derive(Default)]
pub(super) struct Gauge {
    live: AtomicUsize,
    peak: AtomicUsize,
}
impl Gauge {
    const fn new() -> Self {
        Self {
            live: AtomicUsize::new(0),
            peak: AtomicUsize::new(0),
        }
    }
    pub(super) fn enter(&'static self) -> Counter {
        let now = self.live.fetch_add(1, Relaxed) + 1;
        self.peak.fetch_max(now, Relaxed);
        Counter(self)
    }
}
pub(super) struct Counter(&'static Gauge);
impl Drop for Counter {
    fn drop(&mut self) {
        self.0.live.fetch_sub(1, Relaxed);
    }
}
pub(super) static IN_FLIGHT: Gauge = Gauge::new();
pub(super) static WORKING: Gauge = Gauge::new();

#[cfg(windows)]
fn counters() -> (f64, usize, u32) {
    use windows::Win32::{
        Foundation::FILETIME,
        System::{
            ProcessStatus::{GetProcessMemoryInfo, PROCESS_MEMORY_COUNTERS},
            Threading::{GetCurrentProcess, GetProcessHandleCount, GetProcessTimes},
        },
    };
    let ticks = |t: FILETIME| (u64::from(t.dwHighDateTime) << 32) | u64::from(t.dwLowDateTime);
    let (mut start, mut end, mut kernel, mut user) = (
        FILETIME::default(),
        FILETIME::default(),
        FILETIME::default(),
        FILETIME::default(),
    );
    let mut handles = 0;
    let cb = std::mem::size_of::<PROCESS_MEMORY_COUNTERS>() as u32;
    let mut memory = PROCESS_MEMORY_COUNTERS {
        cb,
        ..Default::default()
    };
    // SAFETY: the pseudo handle refers to this process and all output buffers live through each call.
    unsafe {
        let process = GetCurrentProcess();
        GetProcessMemoryInfo(process, &mut memory, cb).unwrap();
        GetProcessHandleCount(process, &mut handles).unwrap();
        GetProcessTimes(process, &mut start, &mut end, &mut kernel, &mut user).unwrap();
    }
    (
        (ticks(kernel) + ticks(user)) as f64 / 10000.0,
        memory.WorkingSetSize,
        handles,
    )
}

#[cfg(windows)]
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "isolated measurement, invoke via the Windows concurrency benchmark"]
async fn native_read_concurrency_probe() {
    const FILES: usize = 192;
    const PASSES: usize = 4;
    let number = |name: &str| std::env::var(name).unwrap().parse::<usize>().unwrap();
    let width = number("TOOLBOX_READ_WIDTH");
    let workers = number("TOOLBOX_READ_WORKERS");
    let kind = std::env::var("TOOLBOX_READ_WORKLOAD").unwrap();
    assert!([1, 2, 4, 8, 16, 32].contains(&width));
    let production = std::env::var("TOOLBOX_READ_PROFILE").as_deref() == Ok("production");
    assert!(if production {
        workers == 8
    } else {
        workers == 4 || workers == width
    });
    assert!(matches!(kind.as_str(), "search" | "read"));
    let root = tempfile::tempdir().unwrap();
    let dir = root.path().join("project");
    std::fs::create_dir(&dir).unwrap();
    let mut items = Vec::new();
    let mut expected = Vec::new();
    let mut total = 0;
    let mut hash = Sha256::new();
    for i in 0..FILES {
        let name = format!("entry{i:03}.txt");
        let mut body = String::new();
        let mut hits = Vec::new();
        for n in 0..(64 + 128 * (i % 4)) {
            let found = i % 3 != 0 && (n + i) % 47 == 0;
            if found {
                hits.push(n + 1);
            }
            let value = if found {
                "测试_needle"
            } else {
                "普通_record"
            };
            body.push_str(&format!("{i:03}/{n:04} {value} {:x>100}\n", i));
        }
        total += body.len();
        hash.update(body.as_bytes());
        std::fs::write(dir.join(&name), &body).unwrap();
        let mut item = json!({"path":format!("/project/{name}")});
        if kind == "search" {
            item["literal"] = json!("测试_needle");
            expected.push(json!({"index":i,"matches":hits}));
        } else {
            expected.push(json!({"index":i,"text":body}));
        }
        items.push(item);
    }
    let identity = projects::Selection::open(&dir).unwrap().identity;
    let project = Arc::new(ProjectRun::open_selected(&dir, &identity, root.path()).unwrap());
    let pool = sqlx::SqlitePool::connect_lazy("sqlite::memory:").unwrap();
    let store = AgentJournal::new(&pool, "benchmark", "read-only");
    let cancel = CancellationToken::new();
    let slots = Arc::new(Semaphore::new(if production { 4 } else { workers }));
    let budget = if production {
        file_workers::FileWorkers::new(&slots)
    } else {
        file_workers::FileWorkers::isolated(&slots)
    };
    let scope = Scope {
        project: Some(&project),
        store: &store,
        slots: slots.clone(),
        cancellation: &cancel,
    };
    let args = json!({"items":items});
    let expected = Value::Array(expected);
    // Request uncached files through the production scoped NTFS read path.
    let view = || Sandbox {
        partial: true,
        ..Sandbox::default()
    };
    let run = |request| view().batch_with_workers(&scope, request, width, budget);
    let verify = |reply: Value| {
        assert_eq!(reply["partial"], false);
        assert!(
            reply["items"] == expected,
            "content, line numbers or input order changed"
        );
        assert_eq!(budget.available(), workers);
        for g in [&WORKING, &IN_FLIGHT] {
            assert_eq!(g.live.load(Relaxed), 0);
        }
    };
    verify(run(args.clone()).await.unwrap());
    for g in [&WORKING, &IN_FLIGHT] {
        g.peak.store(0, Relaxed);
    }
    let (stop, done) = std::sync::mpsc::sync_channel(1);
    let monitor = std::thread::spawn(move || {
        let (mut rss, mut handles, mut samples) = (0, 0, 0);
        loop {
            let (_, m, h) = counters();
            rss = rss.max(m);
            handles = handles.max(h);
            samples += 1;
            if !matches!(
                done.recv_timeout(Duration::from_millis(2)),
                Err(std::sync::mpsc::RecvTimeoutError::Timeout)
            ) {
                break;
            }
        }
        (rss, handles, samples)
    });
    let (cpu0, rss0, h0) = counters();
    let mut laps = Vec::new();
    for _ in 0..PASSES {
        let request = args.clone();
        let start = Instant::now();
        let result = run(request).await.unwrap();
        laps.push(start.elapsed().as_secs_f64() * 1000.0);
        verify(result);
    }
    let (cpu1, rss1, h1) = counters();
    stop.send(()).unwrap();
    let (rss, handles, samples) = monitor.join().unwrap();
    let (_, rss_end, handles_end) = counters();
    let ms = laps.iter().sum::<f64>() / PASSES as f64;
    let result = json!({"kind":kind,"width":width,"workers":workers,"files":FILES,"bytes":total,"digest":format!("{:x}",hash.finalize()),
        "ms":ms,"laps":laps,"cpuMs":(cpu1-cpu0)/PASSES as f64,"rssStart":rss0,"rssPeak":rss.max(rss0).max(rss1),"rssEnd":rss_end,
        "handlesStart":h0,"handlesPeak":handles.max(h0).max(h1),"handlesEnd":handles_end,"samples":samples,
        "inflight":IN_FLIGHT.peak.load(Relaxed),"working":WORKING.peak.load(Relaxed),"outstanding":workers-budget.available()});
    println!("TOOLBOX_READ_RESULT {result}");
}
