import {spawn,spawnSync} from 'node:child_process';
import {createServer} from 'node:http';
import {createServer as netServer} from 'node:net';
import {createInterface} from 'node:readline';
import {fileURLToPath} from 'node:url';
import {resolve,dirname,extname,join,sep} from 'node:path';
import {readFileSync,createReadStream,existsSync,mkdirSync,writeFileSync,appendFileSync,realpathSync,statSync} from 'node:fs';
import {createHash,randomUUID} from 'node:crypto';
import {once} from 'node:events';
import {setTimeout as delay} from 'node:timers/promises';
import {performance} from 'node:perf_hooks';
const [permit,variant,mode,runsArg,series=Date.now().toString(),startRoute]=process.argv.slice(2);
const base=dirname(fileURLToPath(import.meta.url)),runs=Number(runsArg);
if(process.platform!=='win32'||permit!=='--private-desktop'||!['routes','settings','smoke','tray','sleep','terminal','schedule','operation','ai','api','database','transaction','split','burst','idle','mixed','headless','retry','fallback','engine','documents','immediate','oldmenu','popup'].includes(mode)||![variant,series].every(v=>/^[a-zA-Z0-9-]+$/.test(v))||!Number.isSafeInteger(runs)||runs<1||runs>100)throw Error('Requires a non-input desktop, an isolated fixture, a valid label and a bounded run count');
if(!base.toLowerCase().startsWith('d:\\developertoolbox\\')||realpathSync.native(base).toLowerCase()!==base.toLowerCase())throw Error('Non-isolated build path');
if(!/^d:\\developertoolbox\\residency-[0-9]{8}-[0-9]{4}$/i.test(base)) throw Error('Requires a D-drive trial folder');
function inside(path) {
  if(!path.startsWith(base+sep)||realpathSync.native(path).toLowerCase()!==path.toLowerCase())throw Error('Redirected path in test directory');
  return path;
}
const launcher=inside(join(base,'isolated-desktop.exe'));
process.env.RESIDENCY_PARENT=String(process.pid);
process.env.RESIDENCY_DESKTOP="ToolboxMeasure_"+randomUUID().replaceAll('-','');
const proof=spawnSync(launcher,['check'],{encoding:'utf8',windowsHide:true});
if(proof.status!==0||proof.stdout.trim()!=="isolated")throw Error("Private desktop unavailable");
const fixture=join(base,variant), exe=join(fixture,'residency-fixture.exe'), web=join(fixture,'web');
const host='127.0.0.1',port=1439,debug=19892,origin=variant.startsWith('rel')?'http://tauri.localhost':'http://127.0.0.1:1439';
const probe='http://127.0.0.1:19892/json/list';
async function fingerprint(path,markers=[]) {
  const hash=createHash('sha256'),match = markers.map(x=>Buffer.from(x));
  let prev=Buffer.alloc(0);
  for await(const block of createReadStream(path,{highWaterMark:1024*1024})){
    hash.update(block); const b=Buffer.concat([prev,block]);prev=b.subarray(-4096);
    for(let i=match.length-1;i>=0;i--)if(b.includes(match[i]))match.splice(i,1);
  }
  if(match.length)throw Error('Isolated profile markers missing');
  return hash.digest('hex');
}
inside(fixture);inside(web);inside(exe);inside(join(base,'meter.ps1'));
const binary=await fingerprint(exe,['com.toolsdesktop.residency-check',join(base,'isolated')]);
const html=await fingerprint(join(web,'index.html'));
const mime={'.js':'text/javascript','.css':'text/css','.woff2':'font/woff2','.html':'text/html; charset=utf-8','.svg':'image/svg+xml','.wasm':'application/wasm','.json':'application/json','.webp':'image/webp','.png':'image/png','.jpg':'image/jpeg','.ico':'image/x-icon'};
const server=createServer((req,res)=>{
  try {
    const path=decodeURIComponent(new URL(req.url,origin).pathname);
    const file=resolve(web,'.'+(path==='/'?'/index.html':path));
    if(!file.startsWith(web+sep)||!['GET','HEAD'].includes(req.method)||!mime[extname(file)]||!statSync(file).isFile())throw Error('Unexpected request');
    res.setHeader('Content-Type',mime[extname(file)]);
    res.setHeader('Cache-Control','no-cache');
    createReadStream(inside(file)).on('error',()=>res.destroy()).pipe(res);
  }catch{res.writeHead(404).end()}
});
server.listen(port,host);await once(server,'listening');
const meter=spawn(launcher,['meter'],{windowsHide:true,stdio:['pipe','pipe','inherit']});
const samples=createInterface({input:meter.stdout})[Symbol.asyncIterator]();
const routes=['/api','/overview','/database','/ai/chat','/ai/knowledge','/ai/prompt','/files/drafts','/files/explorer','/schedule','/system/ports','/system/environment','/system/network','/terminal/local'];
const settings=['appearance','sync','notifications','developer','about','ai/general','ai/agent','ai/usage','ai/providers','ai/models','ai/plugins','ai/mcp-market','ai/web-search','ai/translation','ai/vector-databases','ai/parser-engines'].map(x=>'/settings/'+x);
try{
 if((await samples.next()).value!=='ready')throw Error('meter not available');
 for(let i=1;i<=runs;i++)await run(i);
}finally{
 meter.stdin.end('0\n');server.closeAllConnections();server.close();
}
async function run(i){
 const label=[variant,mode,series,i].join('-');
 const root=join(inside(join(base,'evidence')),label);
 mkdirSync(root);
 for (let tries=0;;tries++) {
   const guard=netServer();
   try{guard.listen(debug,host);await once(guard,'listening');await new Promise(resolve=>guard.close(resolve));break;}
   catch(e){if(e.code!=='EADDRINUSE'||tries>=30)throw e;await delay(200)}
 }
 const fresh=!series.startsWith('warm');const user=fresh?label:variant+'-'+series+'-'+mode;
 const profile=join(inside(join(base,'isolated')),user);
 if((fresh||i===1)&&existsSync(profile))throw Error('Use a fresh test series');
 if(!existsSync(profile))mkdirSync(profile);
 inside(profile);
 const enabled=false;
 writeFileSync(join(profile,'developer-mode.json'),JSON.stringify({version:1,enabled}));
 const env={...process.env,RESIDENCY_PROFILE:user,WEBVIEW2_USER_DATA_FOLDER:fresh?join(root,'webview'):join(base,'webview-'+user),WEBVIEW2_ADDITIONAL_BROWSER_ARGUMENTS:'--remote-debugging-port=19892',RUST_LOG:'warn,app::performance=info',RUST_BACKTRACE:'0',RUST_LIB_BACKTRACE:'0',_NT_SYMBOL_PATH:fixture};
 if(existsSync(env.WEBVIEW2_USER_DATA_FOLDER))inside(env.WEBVIEW2_USER_DATA_FOLDER);
 if(mode==='fallback')env.RESIDENCY_SIMULATE_NO_TRAY='1';else delete env.RESIDENCY_SIMULATE_NO_TRAY;
 const start=Date.now(),child=spawn(launcher,['fixture',variant,...(['headless','retry','fallback'].includes(mode)?['--background']:[])],{env,stdio:['pipe','pipe','pipe'],cwd:fixture,windowsHide:true});
 child.stdin.on('error',()=>{});
 const r={label,variant,mode,binary,html,start,profile:fresh?'fresh':i===1?'seed':'warm',enabled,desktop:"private",pid:0,rows:[],actions:[],checks:[],errors:[],status:[],exceptions:[]};
 const elapsed=()=>Date.now()-start;
 const say=(...args)=>console.log(label,elapsed(),...args);
 const done=once(child,'exit').then(([code,signal])=>{r.exit={code,signal,ms:elapsed()}});
 let log='',ws,recording=true,stage='startup',seq=0;const waiting=new Map();
 for(const stream of [child.stdout,child.stderr]){
  stream.on('data',buf=>{if(log.length<8000000){log+=buf.toString();appendFileSync(join(root,'native.log'),buf)}});
  createInterface({input:stream}).on('line',line=>{if(/^MEASURE fixture_pid [0-9]+$/.test(line))r.pid=Number(line.split(' ')[2]);if(line.startsWith('MEASURE'))r.status.push({at:elapsed(),line})});
 }
 function send(key){if(!r.exit)child.stdin.write(key+'\n');}
 let q=Promise.resolve();
 function mark(next=stage,closePopup=false){
  if(next!==stage){stage=next;r.actions.push({stage,ms:elapsed()});}
  return q=q.then(async()=>{
   while(!r.exit&&!r.pid&&elapsed()<5000)await delay(5);
   if(r.exit||!r.pid)return;
   meter.stdin.write(String(closePopup?-r.pid:r.pid)+'\n');
   const row=await samples.next();
   if(row.done)throw Error('Meter unavailable');
   const raw=JSON.parse(row.value);
   if(raw.length)r.rows.push({ms:elapsed(),stage:next,raw});
   return raw;
  });
 }
 const sampling=(async()=>{while(recording&&!r.exit){await mark();await delay(stage.includes('idle')?1000:350)}})();
 function save(){writeFileSync(join(root,'result.json'),JSON.stringify(r))}
 function cdp(method,params={}){
   return new Promise((resolve,reject)=>{
    if(ws?.readyState!==1){reject(Error('Page disconnected'));return}
    const id=++seq,timer=setTimeout(()=>{waiting.delete(id);reject(Error('CDP timeout '+method))},20000);
    waiting.set(id,{resolve,reject,timer});ws.send(JSON.stringify({id,method,params}));
   });
 }
 async function call(fn,...args){
   const payload=typeof fn==='string'?fn:'('+fn.toString()+')(...'+JSON.stringify(args)+')';
   const resp=await cdp('Runtime.evaluate',{expression:payload,returnByValue:true,awaitPromise:true});
   if(resp.exceptionDetails)throw Error(resp.exceptionDetails.exception?.description??resp.exceptionDetails.text);
   return resp.result.value;
 }
 async function until(fn,timeout,msg){
  const end=Date.now()+timeout;
  while(Date.now()<end){if(r.exit)throw Error('Unexpected exit '+r.exit.code);const val=await fn();if(val)return val;await delay(35);}
  throw Error('Timed out: '+msg);
 }

 async function connect(tray=false) {
   const page=await until(async()=>{
     try{
      const list=await (await fetch(probe,{signal:AbortSignal.timeout(750)})).json();
      if(variant.startsWith('rel')&&!r.initialOrigin){const first=list.find(z=>z.type==='page'&&z.url.startsWith('http'));if(first)r.initialOrigin=new URL(first.url).origin;}
      return list.find(z=>z.type==='page'&&z.url.startsWith(origin+'/')&&z.url.includes('tray=1')===tray);
     }catch{return null}
   },25000,'verified '+(tray?'tray':'main')+' renderer');
   const url=new URL(page.webSocketDebuggerUrl);
   if(!['127.0.0.1','localhost'].includes(url.hostname)||url.port!==String(debug))throw Error('Unexpected local endpoint');
   const sock=new WebSocket(url);
   ws=sock;
   sock.onmessage=e=>{
     const resp=JSON.parse(e.data);const p=waiting.get(resp.id);
     if(!p){
       if(resp.method==='Runtime.exceptionThrown')r.exceptions.push({stage,at:elapsed(),text:resp.params.exceptionDetails.text});
       return;
     }
     waiting.delete(resp.id);clearTimeout(p.timer);
     if(resp.error)p.reject(Error(resp.error.message));else p.resolve(resp.result);
   };
   sock.onclose=()=>{if(ws===sock){for(const p of waiting.values()){clearTimeout(p.timer);p.reject(Error('closed'));}waiting.clear()}};
   await once(sock,'open');
   await cdp('Runtime.enable');
   await until(()=>call(tray?'!!document.querySelector("#root button")':'!!document.querySelector(".app-shell")'),26000,'shell');
 }
 async function ready(tag,begin=start){
   const initial=await until(()=>call(()=>{
     const s=window.__toolboxUiPerformanceSamples?.().find(x=>x.phase==='startupPresented');
     return s&&{timeOrigin:performance.timeOrigin,visibility:document.visibilityState,focus:document.hasFocus(),sample:s,dpr:devicePixelRatio};
   }),18000,'startupPresented');
   const ms=initial.timeOrigin+initial.sample.durationMs-begin;
   if(series.includes('timing'))initial.timing=await call(()=>({
     trace:window.__toolboxStartupTrace,
     samples:window.__toolboxUiPerformanceSamples?.(),
     entries:performance.getEntries().filter(x=>['paint','navigation','resource','mark','measure'].includes(x.entryType)).map(x=>[x.entryType,x.name.split('?')[0].split('/').at(-1),x.startTime,x.requestStart,x.responseStart,x.responseEnd,x.duration,x.transferSize,x.encodedBodySize])
   }));
   r.checks.push({tag,ms,begin,...initial});
   if(initial.visibility!=='visible'||!initial.sample.succeeded||ms<0)r.errors.push({tag,type:'startup-failed'});
   say(tag,initial.sample.route,ms.toFixed(1),initial.visibility);
   await call(()=>document.querySelector('button[aria-label="展开功能区"]')?.click());
   await mark(tag);
 }
 async function isolateServices(){
   const result=await call(async()=>{
     const file=performance.getEntriesByType('resource').find(x=>x.name.includes('/assets/bindings-'));
     const module=file&&await import(file.name);
     const commands=module&&Object.values(module).find(v=>v&&typeof v==='object'&&typeof v.getNetworkDetails==='function');
     if(!commands)return false;
     window.__gateCommands=commands;
     const fixture=(data)=>async()=>({status:'ok',data});
     Object.assign(commands,{
       getNetworkDetails:fixture({egress:null,egressMessage:'隔离网络',proxy:{enabled:false,source:'test',server:null,autoConfigUrl:null,bypass:null}}),
       authenticateMcpMarket:fixture(null),getMcpMarketCategoryCounts:fixture({sourceTotalCount:0,counts:[]}),
       fetchAllMcpMarket:fixture({items:[],categories:[],sourceTotalCount:0,fetchedPages:1}),
       searchMcpMarket:fixture({items:[],categories:[],currentPage:1,totalPages:1,totalCount:0,pageSize:40}),
       cachedMarketPage:fixture(null)
     });
     return true;
   });
   r.loopback=result;
   if(!result)throw Error('External service boundaries missing');
 }
 async function state(tag){
   await mark(tag);send('status');
   const counters=await call(()=>{
    const els=Array.from(document.querySelectorAll('main.workspace-cached-page'));
    const res=window.__toolboxResidency?.();
    return {visibility:document.visibilityState,focus:document.hasFocus(),resources:res,
        resume:window.__toolboxResumeGeneration!=null,route:window.__toolboxUiPerformanceSamples?.().filter(x=>x.succeeded).at(-1)?.route,state:els.map(x=>[x.dataset.pageState,x.childElementCount,x.hidden]),settings:document.querySelectorAll('.settings-content').length,
        elements:document.getElementsByTagName('*').length,canvases:document.querySelectorAll('canvas').length,readyViews:els.filter(x=>x.childElementCount>0).length,
        editors:document.querySelectorAll('.cm-editor,.xterm').length,animations:document.getAnimations().filter(a=>a.playState==='running').length,
        dialogs:document.querySelectorAll('[role=dialog],[role=alertdialog]').length,
        heap:performance.memory?.usedJSHeapSize};
   });
   const dom=await cdp('Memory.getDOMCounters');
   r.checks.push({tag,...counters,...dom,at:elapsed()});save();
 }
 async function nav(path){
   await mark('visit'+path);
   const check=await call(async (path)=>{
    const panel=path.startsWith('/settings');
    const entry=path==='/settings/appearance'?'a[href="/settings"]':'a[href="'+path+'"],[data-workspace-path="'+path+'"]';
    const nav=path==='/settings/ai/mcp-market'?Array.from(document.querySelectorAll('button')).find(x=>x.textContent.includes('浏览 MCP 市场')):document.querySelector(entry);
    if(!nav)return {path,error:'missing entry'};
    let start,ready;
    return await new Promise(resolve=>{
     let timeout,frame;
     const finish=(entry)=>{window.removeEventListener('toolbox-ui-performance-sample',observe);clearTimeout(timeout);cancelAnimationFrame(frame);resolve(entry)};
     const check=()=>{
       const e=document.querySelector(panel?'.settings-content':'#workspace-content');
       const valid=e&&e.getBoundingClientRect().width>0&&e.getBoundingClientRect().height>0&&e.children.length&&!e.querySelector('.route-loading,.terminal-loading,.ant-skeleton-active,[aria-busy=true]');
       const specific=path==='/overview'?e?.querySelector('.overview-page[data-ready=true]'):
        path==='/schedule'?e?.querySelector('.planner-page[data-ready=true] :is(.gridPane,.month,.agenda,.board)'):
        path==='/system/environment'?e?.querySelectorAll('.environment-table [data-row-id]').length:
        path.startsWith('/system/')?e?.querySelector('.system-sidebar a[aria-current=page][href="'+path+'"]'):
        path==='/settings/ai/usage'?e?.querySelector('.ai-usage-page[data-ready=true]'):
        path==='/settings/notifications'?e?.querySelectorAll('[role=switch]:enabled').length===3:
        path==='/settings/about'?e?.querySelector('.about-settings[data-ready=true] button'):
        path==='/settings/developer'?e?.querySelector('[aria-label=记录运行日志]:enabled'):
        path==='/settings/ai/agent'?e?.querySelector('[aria-label=轻量模型]:enabled'):true;
       if(valid&&specific&&document.visibilityState==='visible'){
         finish({path,ms:performance.now()-start,ready,focused:document.hasFocus(),visible:true,interactive:e.querySelectorAll('button:enabled,input:enabled,a[href],[tabindex]').length});
       }else frame=requestAnimationFrame(check);
     };
     const observe=ev=>{
       if(ev.detail.route!==path)return;
       if(ev.detail.phase==='routeTimeout')return finish({path,error:'routeTimeout',sample:ev.detail});
       if(ev.detail.phase!=='routeReady')return;
       ready=ev.detail;check();
     };
     window.addEventListener('toolbox-ui-performance-sample',observe);
     timeout=setTimeout(()=>finish({path,error:'not ready',ready,last:window.__toolboxUiPerformanceSamples?.().slice(-3)}),16500);
     start=performance.now();nav.click();
    });
   },path);
   if(check.error||!check.ready?.succeeded)r.errors.push(check);
   say('visit',path,check.error??check.ms?.toFixed(1),check.ready?.succeeded);
   r.checks.push(check);await delay(200);await state('settled'+path);
   return check;
 }
 async function home(){
   await call(()=>document.querySelector('.settings-navigation__back')?.click());
   await until(()=>call('!!document.querySelector("#workspace-content")'),5000,'return workspace');await delay(350);
 }
 async function shot(file){
   const snap=await cdp('Page.captureScreenshot',{format:'png',fromSurface:true});writeFileSync(join(root,file+'.png'),Buffer.from(snap.data,'base64'));
 }

 async function hide(){
   await mark('hide');send('hide');await delay(1150);await state('hidden');
 }
 async function restore(again=false){
   await mark('restore');const t=Date.now();
   send('restore');if(again)send('restore');
   if(ws?.readyState!==1){await connect();await ready('reopened',t);await isolateServices()}
   await until(()=>call('document.visibilityState==="visible"&&!!document.querySelector(".app-shell")'),7500,'restore');
   await delay(450);r.checks.push({tag:'restoreProbe',includingSettleMs:Date.now()-t});await state('restored');
 }
 async function verifyMenu(repeats){
   const time=elapsed();
   for(let j=0;j<repeats;j++){
     await mark('popup');send('popup');
     await until(async()=> (await mark())?.[0]?.[12]===1,4500,'single native menu');
     await delay(280);send('status');await mark('openPopup');
     await mark('closingPopup',true);
     await until(async()=> (await mark())?.[0]?.[12]===0,4000,'destroy native menu');
     await delay(180);await mark('closedPopup');
   }
   r.checks.push({tag:'menu',repeats,ms:elapsed()-time});
 }
 async function split(){
   await call(()=>{
     const e=[...document.querySelectorAll('.workspace-tab')].find(e=>e.textContent.includes('概览'))??document.querySelector('[role=tab][data-state=inactive]');
     if(!e)throw Error('No tab enabled');
     const box=e.getBoundingClientRect();
     e.dispatchEvent(new MouseEvent('contextmenu',{bubbles:true,cancelable:true,view:window,clientX:box.x+10,clientY:box.y+10,button:2}));
   });
   await until(()=>call('!!document.querySelector(".workspace-tab-menu")'),4000,'tab menu');
   await call(()=>[...document.querySelectorAll('[role=menuitem]')].find(x=>x.textContent.includes('向右分屏'))?.click());
   await until(()=>call('!!document.querySelector(".workspace-view--split-right")'),4000,'split');
   await delay(600);await state('split');await shot('split');
 }
 try{
   if(mode==='headless'||mode==='retry'){
     send('status');
     await until(()=>r.status.some(x=>x.line.startsWith('MEASURE status false false true 0 ')),8000,'no initial main');
     await delay(2400);await mark('background');send('status');
     await verifyMenu(8);
     await delay(1200);await mark('background-after');send('status');
     if(r.rows.some(x=>x.raw.some(p=>p[2]==='webview')))throw Error('WebView started during headless popup');
     if(mode==='retry'){
       await mark('retry-first');send('fail_restore');
       await until(()=>r.status.some(x=>x.line==='MEASURE restore_failed'),5000,'simulated first rebuild failure');
       const startRetry=elapsed();send('status');
       await until(()=>r.status.some(x=>x.at>=startRetry&&x.line.startsWith('MEASURE status false false true 0 ')),5000,'return to recoverable tray');
       r.checks.push({tag:'first-create-failed',noWindow:true});
     }
     await restore(true);await nav(settings[0]);await home();await state('after');return;
   }
   await connect();await ready('home');await isolateServices();
   if(['smoke','settings','sleep','tray'].includes(mode)||startRoute==='/settings/developer'){
     await call(()=>localStorage.setItem('developer-toolbox.developer-entry.v1','unlocked'));
   }
   await state('baseline');
   if(mode==='fallback'){
     await until(()=>r.status.some(x=>x.line.startsWith('MEASURE status true true false 1 ')),8000,'visible fallback after tray creation failure');
     await nav('/api');await home();await state('after');
   }else if(mode==='engine'){
     await call(()=>{
       localStorage.setItem('developer-toolbox.file-search-engine',JSON.stringify({version:1,engine:'everything'}));
       window.__gateCommands.getEverythingStatus=async()=>({status:'ok',data:{availability:'notInstalled',serviceState:'notInstalled',transport:'none',version:null,canSearch:false,canRetry:false,cleanupWarning:null,message:null}});
     });
     await nav('/files/explorer');
     await until(()=>call(()=>!!document.querySelector('.fm-index-summary[data-engine=everything]')),5000,'Everything preference');
     await state('engine-entered');await delay(6500);await state('engine-paused');await delay(350);
     const active=()=>/"native-file-index": 1/.test(r.status.at(-1)?.line??'');
     const extra=active();r.checks.push({tag:'engine-extra',nativeBefore:extra});
     if(extra!==['before','base3','relbefore'].includes(variant))throw Error('Unexpected native worker on secondary engine');
     await call(()=>document.querySelector('.fm-index-summary')?.click());
     await until(()=>call(()=>!!document.querySelector('.fm-index-dialog')),5000,'index details');
     await call(()=>[...document.querySelectorAll('.fm-index-dialog button')].find(x=>x.textContent.includes('切换到本地索引'))?.click());
     await until(()=>call(()=>!!document.querySelector('.fm-index-summary[data-engine=native]')),5000,'native preference');
     await until(async()=>{send('status');await delay(150);return active()},6000,'start exactly one native index worker');
     await state('native-entered');await nav('/overview');await delay(1200);await state('native-away');
     await nav('/files/explorer');await delay(1000);await state('native-back');await delay(250);
     if(!active())throw Error('Native index did not keep its original owner');
   }else if(mode==='documents'){
     const {documentsScenario}=await import('./b5-webview.mjs');
     await documentsScenario({permit,mode,fresh,call,cdp,until,delay,nav,hide,restore,state,mark,r,startRoute,shot,send,verifyMenu,holdMs:series.startsWith('long')?126000:6500});
   }else if(mode==='immediate'){
     if(!routes.includes(startRoute)&&!settings.includes(startRoute))throw Error('Invalid first route');
     if(startRoute.startsWith('/settings/')&&startRoute!==settings[0])await nav(settings[0]);
     if(['/system/network','/system/environment'].includes(startRoute))await nav('/system/ports');
     if(startRoute==='/settings/ai/mcp-market')await nav('/settings/ai/plugins');
     await nav(startRoute);
   }else if(['terminal','schedule','operation','ai','api','database','transaction','mixed'].includes(mode)){
     const scenarios={terminal:[series.includes('size')?'b2-resize':'b2','terminal'],schedule:['b56','schedule'],operation:['b56','settings'],ai:['b1','ai'],api:['b4','api'],database:['b3','database'],transaction:['b3','transaction'],mixed:['b7','mixed']};
     const [entry,fn]=scenarios[mode];
     const script=await import('./'+entry+(entry==='b2-resize'?'.mjs':'-webview.mjs'));
     await script[fn+'Scenario']({permit,mode,fresh,call,cdp,until,delay,nav,hide,restore,state,mark,r,startRoute,shot,send,verifyMenu,holdMs:series.startsWith('long')?126000:6500});
   }else if(mode==='smoke'){
     await nav('/api');await nav('/overview');await shot('home');
     await nav('/settings/appearance');await nav('/settings/developer');await home();
     await hide();await restore(true);
   }else if(mode==='routes'){
     for(const p of routes)await nav(p);
     await nav('/overview');await delay(1500);await state('after');
   }else if(mode==='settings'&&series.startsWith('saveguard')){
     await nav('/settings/appearance');
     await nav('/settings/notifications');
     const read=()=>call(()=>{
       const btn=document.querySelector('.notification-settings [aria-label="Agent 任务"]');
       const res=window.__toolboxResidency?.();
       return {enabled:btn?.disabled===false,checked:btn?.getAttribute('aria-checked'),
         blocked:res?.settingsBlocked,pending:res?.pending,attempts:window.__testAttempts};
     });
     const original=await until(async()=>{const s=await read();return s.enabled&&s.checked!=null?s:false},6500,'notification switch');
     await call(()=>{
       const api=window.__gateCommands;
       window.__testAttempts=0;
       const save=api.saveTaskNotificationSettings;
       api.saveTaskNotificationSettings=()=>new Promise(resolve=>{
         window.__testAttempts++;
         window.__rejectSave=()=>{
           api.saveTaskNotificationSettings=save;
           resolve({status:'error',error:{message:'Isolated write failure'}});
         };
       });
       document.querySelector('.notification-settings [aria-label="Agent 任务"]').click();
     });
     const busy=async()=>{const s=await read();return s.attempts===1&&s.blocked===1&&s.pending>0&&!s.enabled};
     await until(busy,3500,'pending operation protected');
     await state('pending-save');
     await hide();
     if(!await busy())throw Error('Settings save lost while hidden');
     await restore(true);
     if(!await busy())throw Error('Save replayed or lost on restore');
     await call(()=>window.__rejectSave());
     await until(async()=>{
       const s=await read();
       return s.enabled&&s.attempts===1&&s.checked===original.checked&&s.blocked===0&&s.pending===0&&
         await call(()=>document.body.innerText.includes('通知设置保存失败'));
     },5500,'failed save keeps old value and releases lease');
     await state('save-rejected');
     await nav('/settings/sync');
     await nav('/settings/notifications');
     const final=await read();
     if(final.checked!==original.checked||final.attempts!==1)throw Error('Settings failure changed the stored value');
     await home();await state('workspace-after-failed-save');
     r.checks.push({tag:'notification-save',failed:1,requests:final.attempts,restoredMain:true});
   }else if(mode==='settings'){
     for(const p of settings)await nav(p);
     await home();await state('after');

   }else if(mode==='popup'){
    await hide();await verifyMenu(8);await delay(1200);await state('after');await restore();
   }else if(mode==='oldmenu'){
    if(variant!=='before')throw Error('Only legacy menu');
    const sample=JSON.parse(readFileSync(join(base,'evidence','tray-old-wsl-data.json'),'utf8'));
    const primary=ws;
    for(const theme of ['light','dark','system']){
     await call(theme=>localStorage.setItem("developer-toolbox.ui",JSON.stringify({version:1,theme})),theme);
     if(theme==='light')await hide();
     await mark('open-'+theme);
     send('popup');await connect(true);
     await until(()=>call('document.querySelector(".tray-menu header")?.innerText.includes("后台空闲")'),4300,'empty rows');
     await call('document.fonts.ready.then(()=>true)');
     await delay(250);await shot(theme+'-idle');await mark('idle-'+theme);
     const sizes=await call(()=>({theme:document.documentElement.dataset.theme,dpr:devicePixelRatio,
       boxes:[...document.querySelectorAll('.tray-menu,.tray-menu header,.tray-menu button,.tray-menu h2,.tray-menu footer,.tray-menu p')].map(e=>{
        const b=e.getBoundingClientRect(),css=getComputedStyle(e);return [e.tagName,b.x,b.y,b.width,b.height,css.fontFamily,css.fontSize,css.color,css.backgroundColor]
       })}));
     r.checks.push({tag:'appearance-'+theme,sizes});
     const ok=await call(async (rows)=>{
       const file=performance.getEntriesByType('resource').find(x=>x.name.includes('/assets/bindings-'));
       const module=file&&await import(file.name);
       const commands=module&&Object.values(module).find(v=>typeof v?.listTrayChatTasks==='function');
       if(!commands)return false;
       commands.listTrayChatTasks=async()=>({status:'ok',data:rows});
       return true;
     },sample);
     if(ok){
       await until(()=>call('!!document.querySelector(".tray-task__stop")'),5200,'mocked view');
       await delay(220);await shot(theme+'-busy');await mark('busy-'+theme);
       if(theme==='light'){
        await call(()=>document.querySelector('.tray-task__stop')?.click());await delay(300);
        await shot(theme+'-stop');
        await call(()=>[...document.querySelectorAll('[role=alertdialog] button,[role=dialog] button')].find(b=>b.innerText.includes('取消'))?.click());
        await delay(280);
        await call(()=>[...document.querySelectorAll('.tray-menu footer button')].find(b=>b.innerText.includes('退出'))?.click());await delay(300);
        await shot(theme+'-exit');
        await call(()=>[...document.querySelectorAll('[role=alertdialog] button,[role=dialog] button')].find(b=>b.innerText.includes('取消'))?.click());
        await delay(240);
       }
     }
     const popup = ws;
     await call(()=>window.dispatchEvent(new KeyboardEvent('keydown',{key:'Escape'}))).catch(()=>undefined);
     await until(()=>popup.readyState>1,3600,'popup closed');
     ws=primary;await delay(350);await state('closed-'+theme);
    }
    await restore();
   }else if(mode==='split'){
     await nav('/api');await split();await nav('/settings/appearance');await home();
     await state('back-split');
     await call(()=>document.querySelector('[aria-label="关闭分屏"]')?.click());await delay(100);
     await state('closed-split');send('minimize');await delay(950);await state('minimized');
     send('unminimize');await delay(500);await state('unminimized');
   }else if(['sleep','tray','idle'].includes(mode)){
     if(mode!=='idle'){await nav(settings[0]);await nav('/settings/developer')}
     else await nav('/ai/prompt');
     await hide();await mark('idle');
     await delay(15500);await state('idle16');await mark('idle-low');
     if(mode!=='tray'){
      const t=elapsed();while(elapsed()-t<108000){await delay(3000);send('status');save();}
      await mark('idle125');send('status');await delay(500);
     }
     await restore(true);
     await state('end');await shot('resume');
   }else if(mode==='burst'){
     for(let j=0;j<6;j++)for(const p of ['/ai/prompt','/ai/knowledge','/overview'])await nav(p);
     await delay(3200);await state('after');
   }else throw Error('unimplemented scenario');
 } catch(err) {
   r.errors.push({stage,error:err.message});say('failed',err.message.slice(0,300));
   if(ws?.readyState===1)await shot('failed').catch(()=>{});
 }finally{
   await mark('finish');recording=false;send('status');if(ws)ws.close();await delay(180);send('exit');
   for(let j=0;j<200&&!r.exit;j++)await delay(50);
   if(!r.exit){r.errors.push({stage:'cleanup',error:'did not exit normally'});child.kill();}
   await done;recording=false;await sampling;
   const watched=[...new Set(r.rows.flatMap(row=>row.raw.map(p=>p[0]+':'+p[11])))];
   r.reclamation={watched:watched.length,samples:[]};
   if(watched.length)for(const wait of [0,160,400,900,1500,2500,4500,5000,5000,10000]){
     if(wait)await delay(wait);
     meter.stdin.write('check '+watched.join(',')+'\n');
     const check=await samples.next();
     if(check.done){r.errors.push({stage:'cleanup',error:'Unavailable exit meter'});save();throw Error('Unavailable exit meter')}
     const alive=JSON.parse(check.value);
     r.reclamation.samples.push({ms:elapsed()-r.exit.ms,alive});
     if(!alive.length)break;
     if(wait===2500)r.errors.push({stage:'cleanup',error:'Still running after the original exit window',count:alive.length});
   }
   if(!watched.length || r.reclamation.samples.at(-1)?.alive.length)r.errors.push({stage:'cleanup',error:'Retained process or unavailable exit evidence'});
   if(r.exit.code!==0)r.errors.push({stage:'cleanup',code:r.exit.code});
   if(r.exceptions.length)r.errors.push({stage:'runtime',exceptions:r.exceptions.length});
   save();say('checks',r.checks.length,'errors',r.errors.length,'exit',r.exit.code);
   if(r.errors.length)process.exitCode=1;
 }
}
