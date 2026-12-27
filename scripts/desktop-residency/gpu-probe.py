from pathlib import Path
import re

base = Path(__file__).resolve().parent
if not re.fullmatch(r'/mnt/d/DeveloperToolbox/residency-[0-9]{8}-[0-9]{4}', str(base)):
    raise SystemExit('An isolated Windows source export is required')
windows_dir = 'D:' + str(base)[6:].replace('/', '\\')
p = base / 'project/src-tauri/src/infrastructure/platform/windows/port_processes.rs'
if p.resolve() != p or (base/'project/.git').exists():
    raise SystemExit('Expected exported source only')
s = p.read_text()
def stamp(line,t,init=False):
 global s
 key = '        '+line
 assert s.count(key) == 1,line
 val='let perf = std::time::Instant::now();' if init else 'eprint!(" '+t+'={}",perf.elapsed().as_micros());'
 s = s.replace(key, '        '+val+'\n'+key)
stamp('let refresh = ProcessRefreshKind::nothing()', '', True)
for a,b in [
 ('let mut processes = Vec::with_capacity(system.processes()', 'sysinfo'),
 ('if icon_cache.sampled_at.is_none()', 'base'),
 ('let gpu = icon_cache.gpu','gpu_init'),
 ('let mut listeners = Vec::new();','gpu'),
 ('let tcp_complete = !truncated;','tcp'),
 ('icon_cache.endpoints.clone_from(&tcp_endpoints);','metrics'),
 ('let application_icons = populate_application_icons','udp'),
 ('Ok(SourceCollection {','snapshot_us'),
]:stamp(a,b)
(base/'port-phases.rs').open('x', encoding='utf-8').write(s)
profile = r'''#![allow(dead_code,unused_imports)]
mod error {
    #[derive(Debug)] pub struct AppErrorDto;
    impl AppErrorDto { pub fn new(_: &str, _: impl Into<String>) -> Self {Self} }
    pub type AppResult<T> = Result<T,AppErrorDto>;
}
mod modules {pub mod port_processes {
    #[path=r"BASE\project\src-tauri\src\modules\port_processes\domain.rs"] pub mod domain;
    #[path=r"BASE\project\src-tauri\src\modules\port_processes\model.rs"] pub mod model;
}}
#[path=r"BASE\project\src-tauri\src\infrastructure\platform\windows\process_metrics.rs"]mod process_metrics;
#[path="port-phases.rs"]mod windows_platform;
fn main() {
    let deferred=matches!(std::env::args().nth(1).as_deref(), Some("deferred"));
    for round in 1..=1 {
        let mut cache=windows_platform::ProcessSampleCache::default();
        for i in 1..=2 {
            if i==2 {std::thread::sleep(std::time::Duration::from_millis(1200));}
            eprint!("round={round} index={i}");
            let result=windows_platform::collect_windows(&mut cache,deferred).unwrap();
            eprintln!(" gpu_rows={} processes={} app_icons={} listeners={}",result.processes.iter().filter(|p|p.usage.gpu_percent.is_some()).count(),result.processes.len(),result.application_icons.len(),result.listeners.len());
            if deferred && i==1 { let start=std::time::Instant::now();assert!(cache.prime_gpu()); assert!(!cache.prime_gpu());eprintln!("prime={}",start.elapsed().as_micros()); }
        }
        cache.clear(); assert!(!cache.prime_gpu());
    }
}'''
(base/'port-stages.rs').open('x', encoding='utf-8').write(profile.replace('BASE',windows_dir))
