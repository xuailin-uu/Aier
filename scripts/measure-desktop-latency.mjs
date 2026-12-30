import {spawn} from 'node:child_process';
import {mkdirSync,writeFileSync,appendFileSync,statSync,createReadStream,realpathSync} from 'node:fs';
import {join} from 'node:path';
import {windowsBuildRoot} from './build-storage.mjs';
// Windows-only acceptance harness. Build the isolated fixture as documented in
// docs/启动加载与退出保护修复验证.md; never run against the normal app identifier.
// This harness launches a visible native window. Ordinary invocation must stop
// before touching fixtures or processes; performance consent alone is not
// permission to interrupt the desktop with extra windows.
const args = process.argv.slice(2);
const visibleWindowFlag = '--allow-visible-window';
if (!args.includes(visibleWindowFlag)) {
 console.error('Visible-window measurement is disabled. Use existing logs for nonintrusive analysis; --allow-visible-window requires explicit user permission to open a test window.');
 process.exit(2);
}
if (args.some(arg => arg.startsWith('--') && arg !== visibleWindowFlag)) throw Error('Unsupported measurement option');
const positional = args.filter(arg => arg !== visibleWindowFlag);
if (positional.length > 1) throw Error('Expected at most one measurement label');
const timingPolicy = {startupTargetMs:1000,routeTargetMs:500,toleranceMs:500};
const startupLimitMs = timingPolicy.startupTargetMs + timingPolicy.toleranceMs;
const routeLimitMs = timingPolicy.routeTargetMs + timingPolicy.toleranceMs;
if (process.platform !== 'win32') throw Error('Use the configured Windows Node executable');
const temporaryRoot = join(windowsBuildRoot, 'temp');
mkdirSync(temporaryRoot, { recursive: true });
process.env.TEMP = temporaryRoot;
process.env.TMP = temporaryRoot;
const label = positional[0]??'acceptance';
if (!/^[a-z0-9-]{1,64}$/.test(label)) throw Error('Invalid measurement label');
// An occupied shared preview must not be stopped for acceptance work. Keep the
// alternate endpoint and executable explicit and restricted to isolated fixtures.
const webPort = Number(process.env.TOOLBOX_PERF_WEB_PORT ?? 1421);
if (![1421, 1439].includes(webPort)) throw Error('Unsupported isolated preview port');
const appName = process.env.TOOLBOX_PERF_APP_NAME ?? 'startup-perf-after.exe';
if (!['startup-perf-after.exe', 'environment-perf-after.exe'].includes(appName)) throw Error('Unsupported isolated fixture executable');
const appProcessName = appName.slice(0, -4);
const appIdentifier=appName==='environment-perf-after.exe'?'com.toolsdesktop.startup-perf-acceptance.environment':'com.toolsdesktop.startup-perf-acceptance';
// The alternate fixture is compiled with this fixed data root. Do not redirect
// KnownFolder through a junction: private cloud paths correctly reject reparses.
const fixtureDataRoot=appName==='environment-perf-after.exe'?join(windowsBuildRoot,'environment-perf-data'):null;
if(fixtureDataRoot&&realpathSync.native(fixtureDataRoot).toLowerCase()!==fixtureDataRoot.toLowerCase())throw Error('Environment fixture data must physically reside on D:');
try { await fetch('http://127.0.0.1:19891/json/list', {signal:AbortSignal.timeout(500)}); throw Error('Debug port is occupied'); }
catch (error) { if(error.message==='Debug port is occupied') throw error; }
const executable=join(windowsBuildRoot,appName);
if (statSync(executable).size > 256*1024*1024) throw Error('Fixture exceeds the 256 MiB inspection budget');
const marker=Buffer.from(appIdentifier);
const dataMarker=fixtureDataRoot?Buffer.from(fixtureDataRoot):null;
let confirmed = false;
let confirmedData = !dataMarker;
let suffix = Buffer.alloc(0);
for await (const chunk of createReadStream(executable,{highWaterMark:1024*1024})) {
 const block=Buffer.concat([suffix,chunk]);
 if (block.includes(marker)) confirmed=true;
 if(dataMarker&&block.includes(dataMarker))confirmedData=true;
 if(confirmed&&confirmedData)break;
 suffix=block.subarray(Math.max(0,block.length-Math.max(marker.length,dataMarker?.length??0)));
}
if(!confirmed||!confirmedData) throw Error('Refusing to launch an executable without the isolated fixture identifier and data-root markers');
const root=join(windowsBuildRoot,'startup-perf-'+label+'-'+Date.now());
mkdirSync(root, { recursive: true });
const exe=executable;
const processStart=performance.now();
const processStartEpochMs=Date.now();
const child=spawn(exe,[],{env:{...process.env,WEBVIEW2_USER_DATA_FOLDER:join(root,'webview'),WEBVIEW2_ADDITIONAL_BROWSER_ARGUMENTS:'--remote-debugging-port=19891 '+(process.env.TOOLBOX_PERF_PROXY_ARGUMENTS??'')},stdio:['ignore','pipe','pipe']});
const out = [];
let outputBytes = 0;
const capture=b=>{if(outputBytes+b.length<=4*1024*1024){out.push(b);outputBytes+=b.length;appendFileSync(join(root,'native-live.log'),b);}};
child.stdout.on('data', capture);
child.stderr.on('data', capture);
let exited = false;
let exitCode;
child.on('exit',code=>{exited=true;exitCode=code;});
const sleep = ms => new Promise(resolve => setTimeout(resolve, ms));
let ws;
const pending = new Map();
let seq = 0;
const results={label,mode:'visible-window',timingPolicy:{...timingPolicy,startupLimitMs,routeLimitMs},appPid:child.pid,root,measurements:[],errors:[]};
async function cdp(method,params={}){return new Promise((resolve,reject)=>{const id=++seq;const timer=setTimeout(()=>{pending.delete(id);reject(Error(method+' timed out'));},30000);pending.set(id,{resolve,reject,timer});ws.send(JSON.stringify({id,method,params}));});}
async function ev(expression){const r=await cdp('Runtime.evaluate',{expression,awaitPromise:true,returnByValue:true});if(r.exceptionDetails)throw Error(r.exceptionDetails.exception?.description??r.exceptionDetails.text);return r.result.value;}
async function wait(expression,timeout=120000){const end=Date.now()+timeout;while(Date.now()<end){if(exited)throw Error('app exited');if(await ev(expression))return;await sleep(25);}throw Error('wait '+expression);}
try {
 let page;const end=Date.now()+120000;
 while(Date.now()<end&&!page){if(exited)throw Error("Owned application exited before debugging was ready: "+exitCode);try {page=(await(await fetch('http://127.0.0.1:19891/json/list',{signal:AbortSignal.timeout(1000)})).json()).find(x=>x.type==='page'&&x.url.startsWith('http://127.0.0.1:'+webPort));} catch{}if(!page)await sleep(50);}
 if(!page)throw Error('owned CDP page not found');
 ws=new WebSocket(page.webSocketDebuggerUrl);ws.addEventListener('message',e=>{const r=JSON.parse(e.data);const p=pending.get(r.id);if(!p){if(r.method==='Runtime.exceptionThrown')results.errors.push(r.params.exceptionDetails.exception?.description??r.params.exceptionDetails.text);if(r.method==='Network.loadingFailed')results.errors.push({network:r.params.errorText,blocked:r.params.blockedReason});return;}pending.delete(r.id);clearTimeout(p.timer);r.error?p.reject(Error(r.error.message)):p.resolve(r.result);});
 await new Promise((r,j)=>{ws.addEventListener('open',r,{once:true});ws.addEventListener('error',j,{once:true});});
 await cdp('Runtime.enable');
 await cdp('Network.enable');
 // CDP and the child's stdout are independent pipes. The logging header may
 // arrive just after the debugger connects; wait boundedly without resetting
 // the process-start clock or interacting with an unconfirmed application.
 const identityDeadline=performance.now()+5000;
 const identityConfirmed=()=>{const log=Buffer.concat(out).toString();return log.includes(appIdentifier)&&(!fixtureDataRoot||log.includes(fixtureDataRoot));};
 while(!exited&&!identityConfirmed()&&performance.now()<identityDeadline)await sleep(10);
 if(!identityConfirmed())throw Error('isolated application identifier and data root were not confirmed');

 await wait(`!!document.querySelector('.app-shell')`,45000);
 results.processToShellMs=Math.round(performance.now()-processStart);
 // Record shell visibility first; waiting for the paint sample must not shift its timestamp.
 await wait(`window.__toolboxUiPerformanceSamples?.().some(sample => sample.phase === 'startupPresented')`,17000);
 results.initial=await ev(`({timeOrigin:performance.timeOrigin,visibility:document.visibilityState,focus:document.hasFocus(),metrics:window.__toolboxUiPerformanceSamples?.(),navigation:performance.getEntriesByType('navigation').map(x=>({responseStart:x.responseStart,responseEnd:x.responseEnd,domInteractive:x.domInteractive,load:x.loadEventEnd})),paint:performance.getEntriesByType('paint').map(x=>({name:x.name,ms:x.startTime})),resources:performance.getEntriesByType('resource').reduce((o,x)=>({count:o.count+1,bytes:o.bytes+x.transferSize}),{count:0,bytes:0})})`);
 const presented=results.initial.metrics.find(sample=>sample.phase==='startupPresented'&&sample.succeeded);
 results.processStartEpochMs=processStartEpochMs;
 results.processToPresentedMs=results.initial.timeOrigin+presented.durationMs-processStartEpochMs;
 if(!Number.isFinite(results.processToPresentedMs)||results.processToPresentedMs<0)throw Error('Invalid cross-process presentation timestamp');
 console.log(JSON.stringify({stage:'startup',label,debuggerObservedShellMs:results.processToShellMs,processToPresentedMs:results.processToPresentedMs,initial:results.initial}));
 await ev(`document.querySelector('button[aria-label="展开功能区"]')?.click()`);await sleep(50);
 const agentSettingsOnly = label.includes('agent-settings');
 const notificationsOnly = label.includes('notification-settings');
 const aboutOnly = label.includes('about-settings');
 const developerSettingsOnly = label.includes('developer-settings');
 const usageOnly = label.includes('usage-settings');
 if (aboutOnly || agentSettingsOnly || developerSettingsOnly || notificationsOnly || usageOnly) {
  const path = aboutOnly ? '/settings/about' : notificationsOnly ? '/settings/notifications' : usageOnly ? '/settings/ai/usage' : developerSettingsOnly ? '/settings/developer' : '/settings/ai/agent';
  if (developerSettingsOnly) await ev(`localStorage.setItem("developer-toolbox.developer-entry.v1","unlocked")`);
  await ev(`document.querySelector('a[href="/settings"]')?.click()`);
  await wait(`!!document.querySelector('[data-workspace-path="\${path}"]')`,17000);
 }
 for(const [path,expectedLabel] of (aboutOnly?[['/settings/about','关于']]:notificationsOnly?[['/settings/notifications','通知']]:usageOnly?[['/settings/ai/usage','使用分析']]:agentSettingsOnly?[['/settings/ai/agent','智能体配置']]:developerSettingsOnly?[['/settings/developer','开发者模式']]:label.includes('startup-only')?[]:label.includes('ports-first')?[['/system/ports','系统']]:label.includes('environment-first')?[['/system/ports','系统'],['/system/environment','系统']]:[['/api','接口'],['/overview','概览'],['/database','数据库'],['/ai/chat','AI 对话'],['/ai/knowledge','知识库'],['/ai/prompt','提示词'],['/files/drafts','云文档'],['/files/explorer','文件管理'],['/schedule','日程'],['/terminal/local','终端'],['/system/ports','系统'],['/system/environment','系统'],['/system/network','系统']])){
  const start=performance.now();
  const surface=aboutOnly ? '.about-settings' : notificationsOnly ? '.notification-settings' : usageOnly ? '.ai-usage-page' : agentSettingsOnly ? '.ai-agent-settings' : developerSettingsOnly ? '.developer-settings' : '#workspace-content';
  const element=`document.querySelector('${surface}')`;
  const ready=aboutOnly ? "e.dataset.ready==='true' && e.querySelector('button')" : notificationsOnly ? "e.querySelectorAll('[role=switch]:enabled').length===3" : usageOnly ? "e.dataset.ready==='true'"
   : path==='/overview' ? "e.querySelector('.overview-page[data-ready=true]')"
   : agentSettingsOnly ? "e.querySelector('#ai-agent-heading') && e.querySelector('[aria-label=轻量模型]:enabled')"
   : developerSettingsOnly ? "e.querySelector('#developer-heading') && e.querySelector('[aria-label=记录运行日志]:enabled')"
   : path==='/schedule' ? `e.querySelector('.planner-page[data-ready="true"] .switcher button[aria-pressed="true"]') && e.querySelector('.planner-page :is(.gridPane,.month,.agenda,.board)')`
   : path.startsWith('/system/') ? `e.querySelector('.system-sidebar a[aria-current="page"][href="${path}"]')`
   : `e.getAttribute('aria-label')===${JSON.stringify(expectedLabel)}`;
  await ev(`(()=>{
   const a=document.querySelector('a[href="${path}"],[data-workspace-path="${path}"]');if(!a)throw Error('missing nav ${path}');
   window.__profileProbeCleanup?.();window.__profileVisibleMs=null;
   let ready=false,frame;const observer=new MutationObserver(()=>{if(ready){if(frame)cancelAnimationFrame(frame);frame=requestAnimationFrame(()=>{frame=requestAnimationFrame(check);});}});
   const cleanup=()=>{observer.disconnect();window.removeEventListener('toolbox-ui-performance-sample',sample);clearTimeout(timeout);if(frame)cancelAnimationFrame(frame);delete window.__profileProbeCleanup;};
   const check=()=>{
    const e=${element};
    if(ready&&e&&(${ready})&&e.getBoundingClientRect().width>0&&e.children.length>0&&!e.querySelector('.route-loading,.terminal-loading,.ant-skeleton-active,[aria-busy="true"]')&&(${JSON.stringify(path)}!=='/system/environment'||e.querySelectorAll('.environment-table [data-row-id]').length>0)){
     window.__profileVisibleMs=performance.now()-window.__profileClick;cleanup();
    }
   };
   const sample=event=>{if(event.detail.route!==${JSON.stringify(path)})return;if(event.detail.phase==='routeReady'){ready=true;check();}else if(event.detail.phase==='routeTimeout')cleanup();};
   const timeout=setTimeout(cleanup,17000);window.__profileProbeCleanup=cleanup;
   window.addEventListener('toolbox-ui-performance-sample',sample);observer.observe(document.body,{subtree:true,childList:true,attributes:true,attributeFilter:['class','aria-busy','aria-label','hidden']});
   window.__profileClick=performance.now();a.click();
  })()`);
  try {await wait(`(()=>{const e=${element};return e&&(${ready})&&e.getBoundingClientRect().width>0&&!e.querySelector('.route-loading')&&e.children.length>0})()`,120000);
   results.measurements.push(await ev(`({path:${JSON.stringify(path)},commitMs:Math.round(performance.now()-window.__profileClick),metrics:window.__toolboxUiPerformanceSamples?.().filter(s=>s.route===${JSON.stringify(path)}),className:${element}?.firstElementChild?.className,loading:[...document.querySelectorAll('${surface} .ant-skeleton-active,${surface} [role=status]')].slice(0,8).map(x=>x.getAttribute('role')??'skeleton')})`));
   try {await wait(`window.__toolboxUiPerformanceSamples?.().some(s=>s.route===${JSON.stringify(path)}&&(s.phase==='routeReady'||s.phase==='routeTimeout'))`,17000);} catch{};results.measurements[results.measurements.length-1].finalMetrics=await ev(`window.__toolboxUiPerformanceSamples?.().filter(s=>s.route===${JSON.stringify(path)})`);
   await wait(`!document.querySelector('${surface} .route-loading, ${surface} .terminal-loading, ${surface} .ant-skeleton-active, ${surface} [aria-busy="true"]')`,17000);
   await wait(`Number.isFinite(window.__profileVisibleMs)`,17000);
   Object.assign(results.measurements[results.measurements.length-1], await ev(`({visibleReadyMs:window.__profileVisibleMs,debuggerObservedReadyMs:performance.now()-window.__profileClick,finalClassName:${element}?.firstElementChild?.className})`));
   if (path === '/system/environment') {
    const tabReadyMs = await ev(`new Promise((resolve,reject)=>{
     const button=document.querySelector('.environment-panel:not([hidden]) .environment-switch');
     if(!button||button.disabled||button.textContent!=='PATH 管理'){reject(Error('PATH management button unavailable'));return;}
     const started=performance.now();button.click();
     let frame,readyFrames=0;
     const timer=setTimeout(()=>{if(frame)cancelAnimationFrame(frame);reject(Error('PATH content exceeded ${routeLimitMs}ms'));},${routeLimitMs});
     const check=()=>{
      const panel=document.querySelector('.environment-panel:not([hidden])');
      const table=panel?.querySelector('.environment-path-table');
      const ready=table&&table.getBoundingClientRect().width>0&&Number(table.getAttribute('aria-rowcount'))>1&&table.querySelectorAll('tbody tr[aria-rowindex]').length>0&&!panel.querySelector('[aria-busy=true]');
      readyFrames=ready?readyFrames+1:0;
      if(readyFrames>=2){clearTimeout(timer);resolve(performance.now()-started);return;}
      frame=requestAnimationFrame(check);
     };
     frame=requestAnimationFrame(check);
    })`);
    results.measurements[results.measurements.length-1].pathTabReadyMs=tabReadyMs;
    if(tabReadyMs>routeLimitMs)results.errors.push({pathTabBudget:tabReadyMs});
   }
   console.log(JSON.stringify({stage:'route',label,...results.measurements[results.measurements.length-1]}));await sleep(50);
  } catch(e){results.measurements.push({path,error:e.message,elapsedMs:performance.now()-start});break;}
 }
 results.targetsMet = results.processToPresentedMs <= timingPolicy.startupTargetMs
  && results.initial.metrics.some(sample => sample.phase === 'startupPresented' && sample.succeeded && sample.durationMs <= timingPolicy.startupTargetMs)
  && results.measurements.every(measurement => measurement.visibleReadyMs <= timingPolicy.routeTargetMs
   && (measurement.pathTabReadyMs === undefined || measurement.pathTabReadyMs <= timingPolicy.routeTargetMs)
   && measurement.finalMetrics?.some(sample => sample.phase === 'routeReady' && sample.succeeded && sample.durationMs <= timingPolicy.routeTargetMs));
 results.accepted = results.processToPresentedMs <= startupLimitMs && results.errors.length === 0
  && results.initial.metrics.some(sample => sample.phase === 'startupPresented' && sample.succeeded && sample.durationMs <= startupLimitMs)
  && results.measurements.every(measurement => measurement.visibleReadyMs <= routeLimitMs
   && (measurement.pathTabReadyMs === undefined || measurement.pathTabReadyMs <= routeLimitMs)
   && measurement.finalMetrics?.some(sample => sample.phase === 'routeReady' && sample.succeeded && sample.durationMs <= routeLimitMs));
 results.withinTolerance = results.accepted && !results.targetsMet;
 console.log(JSON.stringify(results));
} catch(error){
 results.errors.push({probe:error instanceof Error?error.message:String(error)});
 throw error;
} finally{
 if(ws?.readyState===1&&!exited){try{await ev(`window.__profileProbeCleanup?.()`);}catch{}}
 // WM_CLOSE now means tray. Only the isolated, identity-checked test
 // process may be explicitly drained after the read-only measurements.
 if (!exited && results.initial && ws?.readyState === 1) {
  try {
   await ev(`(async () => {
    const invoke = window.__TAURI_INTERNALS__.invoke;
    const id = await invoke("register_window_close_guard");
    await invoke("request_application_close", { id });
   })()`);
  } catch { /* Successful destruction can disconnect CDP before the reply. */ }
  for (let i=0; i<80 && !exited; i++) await sleep(50);
  if (exited) results.closeRequestExitCode = 0;
 }
 // Compatibility fallback for earlier fixtures.
 if(!exited){
  const closeScript=`Add-Type -TypeDefinition 'using System; using System.Text; using System.Runtime.InteropServices; public static class ToolboxLatencyClose { public delegate bool Callback(IntPtr h,IntPtr p); [DllImport("user32.dll")] public static extern bool EnumWindows(Callback callback,IntPtr p); [DllImport("user32.dll")] public static extern uint GetWindowThreadProcessId(IntPtr h,out uint pid); [DllImport("user32.dll")] public static extern bool IsWindowVisible(IntPtr h); [DllImport("user32.dll",CharSet=CharSet.Unicode)] public static extern int GetClassName(IntPtr h,StringBuilder s,int max); [DllImport("user32.dll",CharSet=CharSet.Unicode)] public static extern int GetWindowText(IntPtr h,StringBuilder s,int max); [DllImport("user32.dll",SetLastError=true)] public static extern IntPtr SendMessageTimeout(IntPtr h,uint m,IntPtr w,IntPtr l,uint flags,uint timeout,out IntPtr result); public static IntPtr Find(uint pid) { IntPtr found=IntPtr.Zero; EnumWindows(delegate(IntPtr h,IntPtr p) {uint owner;GetWindowThreadProcessId(h,out owner);if(owner!=pid||!IsWindowVisible(h))return true;var cls=new StringBuilder(256);var title=new StringBuilder(256);GetClassName(h,cls,256);GetWindowText(h,title,256);Console.WriteLine("owned-window="+h+" class="+cls);if(cls.ToString()=="Tauri Window")found=h;return true;},IntPtr.Zero);return found;} }'; $owned=Get-Process -Id ${child.pid} -ErrorAction Stop; if($owned.ProcessName -ne '${appProcessName}'){throw 'Unexpected owner'}; $handle=[ToolboxLatencyClose]::Find(${child.pid}); if($handle -eq [IntPtr]::Zero){throw 'Owned Tauri main window was not found'}; [IntPtr]$messageResult=[IntPtr]::Zero; $sent=[ToolboxLatencyClose]::SendMessageTimeout($handle,16,[IntPtr]::Zero,[IntPtr]::Zero,2,2000,[ref]$messageResult); Write-Output ("selected="+$handle+" sent="+$sent); if($sent -eq [IntPtr]::Zero -and (Get-Process -Id ${child.pid} -ErrorAction SilentlyContinue)){throw 'WM_CLOSE delivery failed'}`;
  await new Promise(resolve=>{const closer=spawn('powershell.exe',['-NoProfile','-NonInteractive','-Command',closeScript],{stdio:['ignore','pipe','pipe'],windowsHide:true});let text='';closer.stdout.on('data',b=>text+=b);closer.stderr.on('data',b=>text+=b);const timer=setTimeout(()=>{closer.kill();resolve();},5000);closer.on('exit',code=>{clearTimeout(timer);results.closeRequestExitCode=code;results.closeRequestOutput=text;resolve();});});
 }
 for(let i=0;i<100&&!exited;i++)await sleep(50);
 if(!exited&&ws?.readyState===1){results.closeDiagnostics=await ev(`({dialogCount:document.querySelectorAll('[role=dialog],[role=alertdialog]').length,pathSaveDisabled:document.querySelector('[aria-label="保存 PATH"]')?.disabled,visibility:document.visibilityState,busyCount:document.querySelectorAll('#workspace-content [aria-busy=true]').length})`).catch(()=>null);}

 results.closedNormally = exited;
 // Everything's client is external to the app's shutdown owner. Close it only
 // when this isolated fixture created the sole client; never touch its service
 // or a client that existed before the measurement.
 const cleanupScript = `$ErrorActionPreference='Stop'; Start-Sleep -Milliseconds 500; $clients=@(Get-CimInstance Win32_Process | Where-Object {$_.Name -eq 'Everything.exe'}); $owned=@($clients | Where-Object {$_.ParentProcessId -eq ${child.pid}}); if($owned.Count -eq 1 -and $clients.Count -eq 1){$original=$owned[0]; $helper=Start-Process -FilePath $original.ExecutablePath -ArgumentList '-exit' -PassThru; $null=$helper.WaitForExit(3000); $end=(Get-Date).AddSeconds(5); do {$remaining=Get-CimInstance Win32_Process -Filter ("ProcessId = "+$original.ProcessId); if(-not $remaining){break}; Start-Sleep -Milliseconds 100}while((Get-Date)-lt $end); if($remaining -and $remaining.Name -eq 'Everything.exe' -and $remaining.ParentProcessId -eq ${child.pid} -and $remaining.CreationDate -eq $original.CreationDate){$target=Get-Process -Id $remaining.ProcessId -ErrorAction Stop; $target.Kill(); $null=$target.WaitForExit(1000)}; if(-not $helper.HasExited){$helper.Kill();$null=$helper.WaitForExit(1000)}}`;
 await new Promise(resolve => {
  const cleanup = spawn('powershell.exe',['-NoProfile','-NonInteractive','-Command',cleanupScript],{stdio:'ignore',windowsHide:true});
  const timeout=setTimeout(()=>{cleanup.kill();resolve();},12000);
  cleanup.once('error',()=>{clearTimeout(timeout);resolve();});
  cleanup.once('exit',code=>{clearTimeout(timeout);results.externalCleanupExitCode=code;resolve();});
 });
 if(ws?.readyState===1) ws.close();
 for(const p of pending.values()){clearTimeout(p.timer);p.reject(Error('cleanup'));}pending.clear();
 for(let i=0;i<60&&!exited;i++)await sleep(50);
 if(!exited){child.kill();for(let i=0;i<20&&!exited;i++)await sleep(50);}
 console.log(JSON.stringify({stage:'cleanup',appPid:child.pid,exited,exitCode,closedNormally:results.closedNormally,closeRequestExitCode:results.closeRequestExitCode}));
 child.stdout.destroy(); child.stderr.destroy();
 results.startupSnapshots = (Buffer.concat(out).toString().match(/stage="port_process_startup_snapshot"/g)??[]).length;
 results.expectedStartupSnapshots = Number(results.measurements.some(item => item.path === '/system/ports'));
 writeFileSync(join(root,'native.log'),Buffer.concat(out));writeFileSync(join(root,'results.json'),JSON.stringify(results,null,2));
}

if (!results.accepted || !results.closedNormally || results.closeRequestExitCode !== 0 || results.startupSnapshots !== results.expectedStartupSnapshots || results.externalCleanupExitCode !== 0) process.exitCode = 1;
