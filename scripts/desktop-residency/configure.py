"""Instrument an isolated source export only. There is no production mode."""
import json, pathlib, re, sys
base=pathlib.Path(__file__).resolve().parent
p=base/('baseline-package' if sys.argv[1:]==['baseline'] else 'project')/'src-tauri'
match = re.fullmatch(r"(?:/mnt/d/DeveloperToolbox/|D:\\DeveloperToolbox\\)(residency-[0-9]{8}-[0-9]{4})", str(base), re.I)
if not match or sys.argv[1:] not in [[], ["baseline"]]:
    sys.exit("Requires an exported D-drive desktop fixture")
if p.resolve()!=p or (p.parent/'.git').exists() or (base/'.git').exists():
    sys.exit("Refusing a Git worktree or redirected directory")
profile_root = "D:\\DeveloperToolbox\\" + match[1] + "\\isolated"
for child in ("tauri.conf.json", "Cargo.toml", "src/app_lifecycle.rs", "src/main.rs", "src/lib.rs",
              "src/modules/managed_databases/sqlite.rs", "src/modules/managed_databases/file_transfer.rs",
              "src/commands/managed_databases.rs"):
    if (p/child).resolve() != p/child or not (p/child).is_file():
        sys.exit("Expected a complete disposable export")
f=p/'tauri.conf.json'
c=json.loads(f.read_text())
assert c['identifier'] in ('com.toolsdesktop.app','com.toolsdesktop.residency-check')
c['identifier']='com.toolsdesktop.residency-check'
c['build']['devUrl']='http://127.0.0.1:1439'
c['build']['frontendDist']='../dist-desktop'
c['app']['windows'][0]['title']='Aier · 验证'
f.write_text(json.dumps(c,ensure_ascii=False,indent=2)+'\n')
cargo=p/'Cargo.toml'
text=cargo.read_text()
if 'residency-fixture' not in text:
 text=text.replace('default-run = "tools-desktop"', 'default-run = "residency-fixture"\n\n[[bin]]\nname = "residency-fixture"\npath = "src/main.rs"')
 cargo.write_text(text)
main=p/'src'/'main.rs'
main.write_text(main.read_text().replace('#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]',''))
lib=p/'src'/'lib.rs'
s=lib.read_text()
if 'attach_residency_harness' not in s:
 assert 'app.path().app_data_dir()' in s and 'app.manage(state);' in s
 s=s.replace('app.path().app_data_dir()',r'''Ok(std::path::PathBuf::from(r"FROZEN_ROOT").join(
         std::env::var("RESIDENCY_PROFILE").ok().filter(|name| !name.is_empty() && name.bytes().all(|b|b.is_ascii_alphanumeric() || b==b'-')).unwrap_or_else(||"clean".into())
     ))''')
 s=s.replace('app.manage(state);','app.manage(state);\n            app_lifecycle::attach_residency_harness(app.handle().clone());')
 lib.write_text(s.replace('FROZEN_ROOT',profile_root))
life=p/'src'/'app_lifecycle.rs'
if 'attach_residency_harness' not in life.read_text():
 with life.open('a') as f:
  f.write(r'''
#[cfg(all(windows,feature="desktop"))]
pub(crate) fn attach_residency_harness<R: Runtime>(app: AppHandle<R>) {
    use std::io::BufRead;
    std::thread::spawn(move || {
        for cmd in std::io::stdin().lock().lines().map_while(Result::ok) {
            match cmd.as_str() {
                "restore" => restore(&app),
                "popup" => {
                    if let Err(e)=show_tray_popup(&app,tauri::PhysicalPosition::new(60.0,80.0)){
                        eprintln!("MEASURE popup_failed {e}");
                    }
                }
                "minimize" => if let Some(w)=app.get_webview_window("main"){let _=w.minimize();},
                "unminimize" => if let Some(w)=app.get_webview_window("main"){let _=w.unminimize();let _=w.set_focus();},
                "hide" => if let Some(w)=app.get_webview_window("main"){let _=w.close();},
                "status" => {
                    let main = app.get_webview_window("main");
                    let state = app.state::<AppState>();
                    println!("MEASURE status {} {} {} {} {:?}",main.is_some(),main.is_some_and(|w|w.is_visible().unwrap_or(false)),state.window_close_guard.sleeping(),app.webview_windows().len(),state.tasks.active_counts());
                }
                "exit" => {app.state::<AppState>().shutdown();app.exit(0); break;},
                _=>{}
            }
        }
    });
}
''')

for module,fn,filename,flag,condition in [('file_transfer','pick_export_file','b3-export.sql','b3_export',''),('sqlite','show_file_dialog','b3.sqlite','b3_sqlite','!create_new && '),('file_transfer','pick_script_file','b3.sql','b3_script','')]:
 dbfile=p/'src'/'modules'/'managed_databases'/(module+'.rs')
 content=dbfile.read_text()
 if ('MEASURE '+flag) in content: continue
 off=content.index('use tauri_plugin_dialog::DialogExt;',content.index('async fn '+fn+'('))
 test=r'''if let Ok(profile) = std::env::var("RESIDENCY_PROFILE") {
                if %s!profile.is_empty() && profile.bytes().all(|b|b.is_ascii_alphanumeric() || b==b'-') {
                    let file=std::path::Path::new(r"%s").join(profile).join("%s");
                    if tokio::fs::try_exists(&file).await.unwrap_or(false) {
                        println!("MEASURE %s");
                        return Ok(Some(file));
                    }
                }
            }
            '''%(condition,profile_root,filename,flag)
 if flag=='b3_export':test=test.replace('tokio::fs::try_exists(&file).await.unwrap_or(false)', 'tokio::fs::try_exists(file.with_file_name("b3.sqlite")).await.unwrap_or(false) && !tokio::fs::try_exists(&file).await.unwrap_or(true)')
 dbfile.write_text(content[:off]+test+content[off:])

db=p/'src'/'commands'/'managed_databases.rs'
r=db.read_text()
for name in ('start_database_export','connect_database','open_database_session','start_database_query','control_database_transaction','close_database_connection','start_database_script','resume_database_file_task','cancel_database_file_task'):
 if 'fn '+name+'<' not in r or 'MEASURE b3_'+name in r:continue
 i=r.index('{',r.index('fn '+name+'<'))+1
 r=r[:i]+'\n    println!("MEASURE b3_'+name+'");'+r[i:]
db.write_text(r)

if sys.argv[1:]!=['baseline'] and 'MEASURE notification' not in life.read_text():
    code=life.read_text()
    marker='                "restore" => restore(&app),'
    assert code.count(marker)==1
    handler=r'''                line if line.starts_with("notification:") => {
                    use crate::tasks::{TaskCompletion, TaskCompletionNavigation, TaskCompletionTarget};
                    let id=line.trim_start_matches("notification:");
                    if tray_conversation(id.to_string()).is_none(){continue}
                    let result=app.state::<TaskCompletionNavigation>().activate(TaskCompletion{
                        task_id: uuid::Uuid::new_v4().to_string(),
                        target:TaskCompletionTarget::Agent{conversation_id:id.to_string()},
                    });
                    println!("MEASURE notification {}",result.is_ok());
                    if result.is_ok() {
                        restore(&app);
                        let _=crate::commands::app_lifecycle::TrayActivated{}.emit_to(&app,"main");
                    }
                }
                "exit_from_tray" => exit_from_tray(&app),
'''
    life.write_text(code.replace(marker,handler+marker))

if sys.argv[1:]!=['baseline'] and 'HARNESS_FAIL_RESTORE' not in life.read_text():
    code=life.read_text()
    marker='                "restore" => restore(&app),'
    assert code.count(marker)==1
    handler='''                "fail_restore" => {
                    HARNESS_FAIL_RESTORE.store(true, std::sync::atomic::Ordering::Release);
                    restore(&app);
                }
'''
    code=code.replace(marker,handler+marker)
    original='let built = app.config().app.windows.iter().find(|c| c.label == "main")'
    assert code.count(original)==1
    code=code.replace(original,'''let built = app.config().app.windows.iter().find(|c| c.label == "main")
                    .filter(|_| !HARNESS_FAIL_RESTORE.swap(false, std::sync::atomic::Ordering::AcqRel))''')
    original='                        tracing::error!(target:"app::performance", ?generation, "tray restore failed");'
    assert code.count(original)==1
    code=code.replace(original,'                        println!("MEASURE restore_failed");\n'+original)
    original='    if ensure_tray(app).is_err() {'
    assert code.count(original)==1
    code=code.replace(original,'    if std::env::var_os("RESIDENCY_SIMULATE_NO_TRAY").is_some() || ensure_tray(app).is_err() {')
    code+='''\n#[cfg(all(windows, feature="desktop"))]
static HARNESS_FAIL_RESTORE: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
'''
    life.write_text(code)
