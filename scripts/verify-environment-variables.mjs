// Risk-specific frontend regression. All environment IPC is mocked; no registry writes.
// Run with the project's Windows pnpm: pnpm exec node scripts/verify-environment-variables.mjs
import assert from 'node:assert/strict';
import { spawn } from 'node:child_process';
import { existsSync } from 'node:fs';
import { readFile, writeFile } from 'node:fs/promises';
import { dirname, join, resolve } from 'node:path';
import { fileURLToPath } from 'node:url';
import { createServer } from 'vite';
import { createBuildTempDir } from './build-storage.mjs';

if (process.platform !== 'win32') throw Error('This probe requires the configured Windows Node and Edge.');
const root = resolve(dirname(fileURLToPath(import.meta.url)), '..');
const folder = await createBuildTempDir('environment-frontend-');
const edge = 'C:\\Program Files (x86)\\Microsoft\\Edge\\Application\\msedge.exe';
assert.ok(existsSync(edge), 'Windows Edge is available');
const fixturePath = '/__environment_fixture__.tsx';
const htmlPath = '/__environment_fixture__.html';
const fixture = String.raw`
import React, {useState} from 'react';
import {createRoot} from 'react-dom/client';
import {MemoryRouter,useNavigate} from 'react-router-dom';
import {QueryClient,QueryClientProvider} from '@tanstack/react-query';
import {AppShell} from '/src/components/shell/AppShell';
import {useWorkspaceProtection} from '/src/components/shell/WorkspaceProtection';
import {EnvironmentVariablesPage} from '/src/features/environment-variables/EnvironmentVariablesPage';
import {Toaster} from '/src/components/ui/Sonner';
import {commands} from '/src/lib/ipc/bindings';
import {useUiStore} from '/src/stores/ui-store';
import '/src/styles/tokens.css';
import '/src/styles/app.css';
const row=(name,value,scope='windowsUser',editable=true)=>({rowId:scope+':'+name,scope,sourceLabel:scope==='windowsUser'?'Windows 用户':'Windows 系统',distribution:null,name,value,valueKind:'string',isPath:name==='Path',redacted:!editable,editable});
const f=window.fixture={reads:0,writes:[],opened:[],copies:[],failScope:null,failRead:false,failWrite:false,holdWrite:false,release:null,closed:false,rows:[row('USER_HOME','D:\\Fixture'),row('EMPTY',''),row('READ_ONLY','••••', 'windowsUser',false),row('Path','D:\\SDK;D:\\Tools'),row('SYS_HOME','D:\\System','windowsSystem'),row('Path','D:\\SystemBin','windowsSystem')]};
f.initialRows=structuredClone(f.rows);
const snapshot=()=>({capturedAt:'2026-11-06T00:00:00Z',truncated:false,restoreAvailable:true,restoreLabel:null,sources:['windowsUser','windowsSystem'].map(scope=>({scope,label:scope==='windowsUser'?'Windows 用户':'Windows 系统',distribution:null,state:'available',message:null,editable:true})),rows:structuredClone(f.rows)});
const ok=data=>({status:'ok',data});
commands.listEnvironmentVariables=async()=>{f.reads++;if(f.failRead)throw Error('fixture 读取失败');return ok(snapshot());};
commands.saveEnvironmentVariable=async request=>{f.writes.push(structuredClone(request));if(f.holdWrite)await new Promise(resolve=>f.release=resolve);if(f.failWrite||f.failScope===request.scope)throw Error('fixture 写入冲突');const current=f.rows.find(x=>x.scope===request.scope&&x.name===request.originalName);if(current){current.name=request.name;current.value=request.pathEntries?.join(';')??request.value;}else f.rows.push(row(request.name,request.pathEntries?.join(';')??request.value,request.scope));return ok(snapshot());};
commands.deleteEnvironmentVariable=async request=>{f.rows=f.rows.filter(x=>x.name!==request.name||x.scope!==request.scope);return ok(snapshot());};
commands.restoreEnvironmentVariableChange=async()=>ok(snapshot());
commands.openEnvironmentDirectory=async request=>{f.opened.push(request);return ok(null);};
Object.defineProperty(navigator,'clipboard',{value:{writeText:async text=>{f.copies.push(text);}}});
commands.openEnvironmentSettings=async()=>ok(null);
commands.recordFrontendPerformance=async()=>ok(null);
const client=new QueryClient({defaultOptions:{queries:{retry:false,refetchOnWindowFocus:false}}});
window.refreshFixture=()=>client.invalidateQueries({queryKey:['environment-variables']});
window.fixtureTheme=value=>useUiStore.getState().setTheme(value);
useUiStore.getState().setSidebarCollapsed(true);
function Surface(){const [open,setOpen]=useState(true);const protection=useWorkspaceProtection();window.closeFixture=()=>protection.request(['/system/environment'],()=>{f.closed=true;setOpen(false);});return React.createElement(open?EnvironmentVariablesPage:'div',null,open?null:'fixture closed');}
function Harness(){window.fixtureNavigate=useNavigate();return React.createElement(React.Fragment,null,React.createElement(AppShell,{renderWorkspaceRoute:path=>React.createElement(path==='/system/environment'?Surface:'div')}),React.createElement(Toaster));}
createRoot(document.getElementById('root')).render(React.createElement(QueryClientProvider,{client},React.createElement(MemoryRouter,{initialEntries:['/system/environment']},React.createElement(Harness))));
`;
const server = await createServer({ root, cacheDir: join(folder, 'vite'), server: {host:'127.0.0.1',port:0}, plugins:[{
  name:'environment-isolated-fixture',
  resolveId(id){if(id===fixturePath)return '\0environment-fixture.tsx';},
  load(id){if(id==='\0environment-fixture.tsx')return fixture;},
  configureServer(vite){vite.middlewares.use(async(req,res,next)=>{if(req.url?.split('?')[0]!==htmlPath)return next();try{const html=await vite.transformIndexHtml(htmlPath,`<!doctype html><html><head><meta charset="utf-8"><title>Environment isolated frontend verification</title></head><body><div id="root"></div><script type="module" src="${fixturePath}"></script></body></html>`);res.setHeader('Content-Type','text/html');res.end(html);}catch(error){next(error);}});},
}] });
const delay=ms=>new Promise(resolve=>setTimeout(resolve,ms));
let browser, ws, sequence=0, debugPort, webPort;
const pending=new Map(), checks=[], runtimeErrors=[], nativeDialogs=[];
const pass=name=>{checks.push(name);console.log('PASS '+name);};
async function command(method,params={}){return new Promise((resolve,reject)=>{const id=++sequence;const timer=setTimeout(()=>{pending.delete(id);reject(Error(method+' timed out'));},15000);pending.set(id,{resolve,reject,timer});ws.send(JSON.stringify({id,method,params}));});}
async function evaluate(expression){const result=await command('Runtime.evaluate',{expression,awaitPromise:true,returnByValue:true});if(result.exceptionDetails)throw Error(result.exceptionDetails.exception?.description??result.exceptionDetails.text);return result.result.value;}
async function wait(expression,timeout=20000){const deadline=Date.now()+timeout;while(Date.now()<deadline){if(await evaluate(expression))return;await delay(50);}throw Error('Timed out: '+expression);}
async function point(expression,button='left'){await wait(`(()=>{const e=${expression};if(!e)return false;const r=e.getBoundingClientRect(),h=document.elementFromPoint(r.x+r.width/2,r.y+r.height/2);return h===e||e.contains(h);})()`);const p=await evaluate(`(()=>{const e=${expression};if(!e)throw Error('Missing click target');const r=e.getBoundingClientRect();return {x:r.x+r.width/2,y:r.y+r.height/2};})()`);await command('Input.dispatchMouseEvent',{type:'mouseMoved',...p});await command('Input.dispatchMouseEvent',{type:'mousePressed',...p,button,clickCount:1});await command('Input.dispatchMouseEvent',{type:'mouseReleased',...p,button,clickCount:1});await delay(80);}
const click=selector=>point(`document.querySelector(${JSON.stringify(selector)})`);
const textButton=(selector,text)=>point(`[...document.querySelectorAll(${JSON.stringify(selector)})].find(e=>e.textContent.trim()===${JSON.stringify(text)})`);
async function switchView(title){
  await textButton('.environment-panel:not([hidden]) .environment-switch',title);
  await wait(`document.querySelector('.environment-variables-header h1')?.textContent===${JSON.stringify(title)}`);
}
async function key(key,code){await command('Input.dispatchKeyEvent',{type:'keyDown',key,code:key===' '?'Space':key,windowsVirtualKeyCode:code});await command('Input.dispatchKeyEvent',{type:'keyUp',key,code:key===' '?'Space':key,windowsVirtualKeyCode:code});await delay(80);}
async function fill(selector,value){await evaluate(`(()=>{const e=document.querySelector(${JSON.stringify(selector)});const p=e.tagName==='TEXTAREA'?HTMLTextAreaElement.prototype:HTMLInputElement.prototype;Object.getOwnPropertyDescriptor(p,'value').set.call(e,${JSON.stringify(value)});e.dispatchEvent(new Event('input',{bubbles:true}));})()`);await delay(30);}
async function discard(){await wait(`!!document.querySelector('[role=alertdialog]')`);await textButton('[role=alertdialog] button','放弃并继续');await wait(`!document.querySelector('[role=alertdialog]')&&!document.querySelector('[role=dialog]')`);}
async function edit(name='USER_HOME'){await click(`[aria-label="${name} 的更多操作"]`);await wait(`!!document.querySelector('[role=menu]')`);await textButton('[role=menuitem]','编辑');await wait(`!!document.querySelector('.environment-variable-dialog')`);}
async function screenshot(name){await command('Page.bringToFront');await evaluate('new Promise(resolve=>requestAnimationFrame(()=>requestAnimationFrame(resolve)))');await delay(250);const picture=await command('Page.captureScreenshot',{format:'png',captureBeyondViewport:false});await writeFile(join(folder,name+'.png'),Buffer.from(picture.data,'base64'));}
try{
  await server.listen();webPort=server.httpServer.address().port;
  const url=`http://127.0.0.1:${webPort}${htmlPath}`;
  browser=spawn(edge,['--headless=new','--disable-gpu','--no-first-run','--no-default-browser-check','--remote-debugging-address=127.0.0.1','--remote-debugging-port=0',`--user-data-dir=${join(folder,'edge')}`,url],{stdio:'ignore',windowsHide:true});
  browser.on('error',error=>runtimeErrors.push(error.message));
  let portText;for(let i=0;i<200&&!portText;i++){try{portText=await readFile(join(folder,'edge','DevToolsActivePort'),'utf8');}catch{await delay(50);}}
  assert.ok(portText,'Owned Edge debugging endpoint started');debugPort=Number(portText.split('\n')[0]);
  const target=(await(await fetch(`http://127.0.0.1:${debugPort}/json/list`,{signal:AbortSignal.timeout(5000)})).json()).find(page=>page.type==='page'&&page.url.startsWith(url));assert.ok(target,'Owned fixture page found');
  ws=new WebSocket(target.webSocketDebuggerUrl);
  ws.addEventListener('message',event=>{const r=JSON.parse(event.data);const task=pending.get(r.id);if(task){pending.delete(r.id);clearTimeout(task.timer);r.error?task.reject(Error(r.error.message)):task.resolve(r.result);}else if(r.method==='Page.javascriptDialogOpening'){nativeDialogs.push(r.params.type);void command('Page.handleJavaScriptDialog',{accept:false});}else if(r.method==='Runtime.exceptionThrown')runtimeErrors.push(r.params.exceptionDetails.exception?.description??r.params.exceptionDetails.text);});
  await new Promise((resolve,reject)=>{ws.addEventListener('open',resolve,{once:true});ws.addEventListener('error',reject,{once:true});});
  await command('Runtime.enable');await command('Page.enable');
  await command('Emulation.setDeviceMetricsOverride',{width:1280,height:720,deviceScaleFactor:1,mobile:false});
  await wait(`!!document.querySelector('[aria-label="USER_HOME 的更多操作"]')`,60000);

  assert.equal(await evaluate(`document.querySelector('.environment-table').getAttribute('aria-rowcount')`),'5');
  assert.ok(await evaluate(`document.querySelector('[aria-label="环境变量来源"]').textContent.includes('全部')`));
  assert.ok(await evaluate(`document.querySelector('.environment-table thead').textContent.includes('来源')&&!document.querySelector('.environment-table thead').textContent.includes('创建日期')&&document.querySelector('.environment-table thead').querySelectorAll('th').length===5`));pass('default all sources with source tags and no creation-date column');
  await click('[aria-label="复制 USER_HOME：变量=值"]');await wait(`window.fixture.copies.length===1`);assert.equal(await evaluate('window.fixture.copies[0]'),'USER_HOME=D:\\Fixture');
  await click('[aria-label="打开 USER_HOME 的目录"]');await wait(`window.fixture.opened.length===1`);assert.ok(await evaluate(`document.querySelector('[aria-label="复制 READ_ONLY：变量=值"]').disabled`));pass('inline copy uses NAME=value and inline open calls typed IPC; redacted copy disabled');
  await evaluate(`document.querySelector('[data-row-id="windowsUser:USER_HOME"]').dispatchEvent(new MouseEvent('dblclick',{bubbles:true}))`);await wait(`!!document.querySelector('.environment-variable-dialog')`);
  await fill('.environment-form textarea','未保存中文草稿');await evaluate(`window.refreshFixture()`);await delay(100);assert.equal(await evaluate(`document.querySelector('.environment-form textarea').value`),'未保存中文草稿');
  await key('Escape',27);await wait(`!!document.querySelector('[role=alertdialog]')`);await textButton('[role=alertdialog] button','取消');await wait(`!document.querySelector('[role=alertdialog]')`);assert.equal(await evaluate('window.fixture.writes.length'),0);
  await textButton('.environment-form .dialog-actions button','取消');await discard();pass('double-click opens variable editor; refresh and canceled dismissal preserve the draft');
  await edit();await fill('.environment-form textarea','待保存内容');await evaluate(`window.fixture.holdWrite=true;window.fixture.failWrite=true;document.querySelector('.environment-form').requestSubmit();document.querySelector('.environment-form').requestSubmit()`);await wait(`!!window.fixture.release`);assert.equal(await evaluate('window.fixture.writes.length'),1);
  await evaluate(`window.closeFixture();undefined`);await delay(100);assert.equal(await evaluate('window.fixture.closed'),false);await evaluate(`window.fixture.release()`);await wait(`!!document.querySelector('[role=alertdialog]')`);await textButton('[role=alertdialog] button','取消');await wait(`!document.querySelector('[role=alertdialog]')`);assert.equal(await evaluate(`document.querySelector('.environment-form textarea').value`),'待保存内容');
  await evaluate(`window.fixture.holdWrite=false;window.fixture.failWrite=false`);await textButton('.environment-form .dialog-actions button','保存');await wait(`!document.querySelector('.environment-variable-dialog')`);pass('single in-flight variable save, failed-write retention and retry');
  await click('[aria-label="环境变量来源"]');await wait(`!!document.querySelector('[role=listbox]')`);await textButton('[role=option]','系统变量');await wait(`!document.querySelector('[data-row-id="windowsUser:USER_HOME"]')`);
  await click('[aria-label="新建变量"]');await wait(`!!document.querySelector('.environment-variable-dialog')`);assert.ok(await evaluate(`document.querySelector('.environment-form [data-slot=select-trigger]').textContent.includes('Windows 系统')`));await textButton('.environment-form .dialog-actions button','取消');await wait(`!document.querySelector('[role=dialog]')`);pass('source dropdown filters rows and sets the create-dialog source');
  await click('[aria-label="环境变量来源"]');await textButton('[role=option]','全部来源');
  await evaluate(`window.fixture.failRead=true;window.refreshFixture();undefined`);await wait(`!!document.querySelector('.environment-refresh-error')`);assert.ok(await evaluate(`!!document.querySelector('[aria-label="USER_HOME 的更多操作"]')`));await evaluate(`window.fixture.failRead=false;window.refreshFixture()`);await wait(`!document.querySelector('.environment-refresh-error')`);pass('refresh failure preserves cached rows and recovers');
  await switchView('PATH 管理');await wait(`!!document.querySelector('.environment-panel:not([hidden]) .environment-path-table')`);assert.equal(await evaluate(`document.querySelectorAll('.environment-path-dialog').length`),0);assert.equal(await evaluate(`document.querySelectorAll('.environment-path-table tbody tr').length`),3);
  await evaluate(`document.querySelector('.environment-path-table tbody tr').dispatchEvent(new MouseEvent('dblclick',{bubbles:true}))`);await wait(`!!document.querySelector('.environment-path-input')`);await fill('.environment-path-input','D:\\Edited');await key('Enter',13);await wait(`!document.querySelector('.environment-path-input')`);
  await switchView('环境变量');await switchView('PATH 管理');assert.ok(await evaluate(`document.querySelector('.environment-path-table').textContent.includes('Edited')`));await evaluate(`window.refreshFixture()`);await delay(100);assert.ok(await evaluate(`document.querySelector('.environment-path-table').textContent.includes('Edited')`));pass('PATH preserves edits across view switches and refresh');
  await evaluate(`document.querySelector('[aria-label="调整目录 1 的顺序"]').focus()`);await key(' ',32);await wait(`document.querySelector('[aria-label="调整目录 1 的顺序"]').getAttribute('aria-pressed')==='true'`);await delay(80);await key('ArrowDown',40);await delay(100);await key(' ',32);await wait(`!document.querySelector('[aria-pressed=true]')`);await delay(100);assert.ok(await evaluate(`document.querySelectorAll('.environment-path-table tbody tr code')[1].textContent.includes('Edited')`));pass('keyboard drag handle reorders within its source');
  await click('[aria-label="保存 PATH"]');await wait(`document.querySelector('[aria-label="保存 PATH"]').disabled&&!document.querySelector('.is-spinning')`);assert.deepEqual(await evaluate('window.fixture.writes.at(-1).pathEntries'),['D:\\Tools','D:\\Edited']);pass('PATH save writes the reordered draft with the original optimistic-lock value');
  await evaluate(`document.querySelector('.environment-path-table tbody tr').dispatchEvent(new MouseEvent('dblclick',{bubbles:true}))`);await fill('.environment-path-input','D:\\Cancelled');await key('Escape',27);assert.ok(await evaluate(`document.querySelector('.environment-path-table tbody tr code').textContent.includes('Tools')`));pass('Escape restores the current inline edit');
  await click('[aria-label="新增 PATH 目录"]');await textButton('[role=menuitem]','新增到用户 PATH');await wait(`!!document.querySelector('.environment-path-input')`);await fill('.environment-path-input','D:\\NewFolder');await key('Enter',13);await click('[aria-label="复制目录 3"]');await wait(`window.fixture.copies.at(-1)==='D:\\\\NewFolder'`);await click('[aria-label="从 PATH 移除目录 3"]');assert.equal(await evaluate(`document.querySelectorAll('.environment-path-table tbody tr').length`),2);pass('add, edit, copy and remove PATH entries without opening a modal');
  await click('[aria-label="PATH 来源"]');await textButton('[role=option]','全部');await wait(`!document.querySelector('[role=listbox]')`);await delay(100);
  // Edit both scopes and fail the second write. Retrying must only save system PATH.
  await evaluate(`document.querySelectorAll('.environment-path-table tbody tr')[0].dispatchEvent(new MouseEvent('dblclick',{bubbles:true}))`);await fill('.environment-path-input','D:\\UserAgain');await key('Enter',13);
  await evaluate(`document.querySelectorAll('.environment-path-table tbody tr')[2].dispatchEvent(new MouseEvent('dblclick',{bubbles:true}))`);await fill('.environment-path-input','D:\\SystemAgain');await key('Enter',13);await evaluate(`window.fixture.failScope='windowsSystem'`);await click('[aria-label="保存 PATH"]');await wait(`!!document.querySelector('.environment-path-error')`);const savedCount=await evaluate('window.fixture.writes.length');await evaluate(`window.fixture.failScope=null`);await click('[aria-label="保存 PATH"]');await wait(`document.querySelector('[aria-label="保存 PATH"]').disabled&&!document.querySelector('.environment-path-error')`);assert.equal(await evaluate('window.fixture.writes.length'),savedCount+1);assert.equal(await evaluate('window.fixture.writes.at(-1).scope'),'windowsSystem');pass('partial success cleans only the saved source; retry does not replay it');
  await evaluate(`document.querySelector('.environment-path-table tbody tr').dispatchEvent(new MouseEvent('dblclick',{bubbles:true}))`);await fill('.environment-path-input','D:\\UnsavedClose');await key('Enter',13);await evaluate(`window.closeFixture();undefined`);await wait(`!!document.querySelector('[role=alertdialog]')`);await textButton('[role=alertdialog] button','取消');await wait(`!document.querySelector('[role=alertdialog]')`);assert.equal(await evaluate('window.fixture.closed'),false);await click('[aria-label="保存 PATH"]');await wait(`document.querySelector('[aria-label="保存 PATH"]').disabled&&!document.querySelector('.is-spinning')`);pass('workspace close cancellation preserves unsaved PATH without implicit writes');
  for(const [theme,system] of [['light','light'],['dark','dark'],['system','light'],['system','dark']]){
    await command('Emulation.setEmulatedMedia',{features:[{name:'prefers-color-scheme',value:system}]});await evaluate(`window.fixtureTheme(${JSON.stringify(theme)})`);await wait(`document.documentElement.dataset.theme===${JSON.stringify(theme==='system'?system:theme)}`);
    for(const tab of ['环境变量','PATH 管理']){
      await command('Emulation.setDeviceMetricsOverride',{width:1280,height:720,deviceScaleFactor:1,mobile:false});await delay(150);
      await switchView(tab);
      for(const width of [1280,960,480]){
        await command('Emulation.setDeviceMetricsOverride',{width,height:720,deviceScaleFactor:1,mobile:false});await delay(80);
        assert.ok(await evaluate(`(()=>{const b=document.querySelector('.environment-panel:not([hidden]) .environment-switch');return b.clientWidth>=b.scrollWidth&&getComputedStyle(b).color!=='rgba(0, 0, 0, 0)';})()`),`${theme}/${system} ${width} switch label visible`);
        assert.ok(await evaluate(`(()=>{const p=document.querySelector('.environment-variables-page'),f=document.querySelector('.environment-panel:not([hidden]) .environment-toolbar-filter-row');return f.scrollWidth<=f.clientWidth+1&&p.scrollWidth<=p.clientWidth+1;})()`),`${theme}/${system} ${width} no outer overflow`);
        assert.equal(await evaluate(`getComputedStyle(document.querySelector('.environment-panel:not([hidden]) .environment-table-region'),'::-webkit-scrollbar-button').display`),'none');await screenshot(`tabs-${tab==='环境变量'?'variables':'path'}-${theme}-${system}-${width}`);
      }
    }
    pass(`${theme}/${system}: both views at 1280/960/480 widths, semantic surfaces and custom scrollbars`);
  }
  await command('Emulation.setDeviceMetricsOverride',{width:1280,height:720,deviceScaleFactor:1,mobile:false});await switchView('环境变量');
  await switchView('PATH 管理');await evaluate(`window.fixture.rows=[{...window.fixture.rows.find(row=>row.isPath),value:Array.from({length:512},(_,i)=>'D:\\\\Dir'+i).join(';')}];window.refreshFixture()`);await wait(`document.querySelector('.environment-path-table').getAttribute('aria-rowcount')==='513'`);assert.ok(await evaluate(`document.querySelectorAll('.environment-path-table tbody tr').length<80`));await evaluate(`document.querySelector('.environment-panel:not([hidden]) .environment-table-region').scrollTop=1e8`);await wait(`!!document.querySelector('[aria-label="复制目录 512"]')`);pass('512 PATH entries remain virtualized and scrollable');await switchView('环境变量');
  await evaluate(`window.fixture.rows=Array.from({length:1200},(_,i)=>({...window.fixture.rows[0],rowId:'long:'+i,name:'LONG_'+i,value:'长路径'.repeat(150),isPath:false}));window.refreshFixture()`);await wait(`document.querySelector('.environment-table').getAttribute('aria-rowcount')==='1201'`);assert.ok(await evaluate(`document.querySelectorAll('.environment-table [data-row-id]').length<80`));await evaluate(`document.querySelector('.environment-table-region').scrollTop=1e8`);await wait(`!!document.querySelector('[aria-label="LONG_1199 的更多操作"]')`);pass('1200 ordinary variables remain virtualized and scrollable');
  await evaluate(`window.fixtureNavigate('/other')`);await wait(`document.getElementById('bottom-status-bar-left-slot').textContent===''&&document.getElementById('bottom-status-bar-right-slot').textContent===''`);pass('inactive workspaces release their global status content');
  assert.deepEqual(nativeDialogs,[],'No unexpected native dialogs');assert.deepEqual(runtimeErrors,[],'No browser runtime exceptions');pass('no browser runtime exceptions');
  await writeFile(join(folder,'results.json'),JSON.stringify({passed:checks.length,failed:0,checks,webPort,debugPort,environment:'Windows Edge headless; mocked environment IPC; no native registry writes'},null,2));
  console.log(JSON.stringify({passed:checks.length,failed:0,folder}));
}catch(error){if(ws?.readyState===WebSocket.OPEN){await writeFile(join(folder,'failure-state.json'),JSON.stringify(await evaluate(`({dialogs:[...document.querySelectorAll('[role=dialog],[role=alertdialog]')].map(e=>({role:e.getAttribute('role'),text:e.textContent})),active:document.activeElement?.outerHTML?.slice(0,2000)})`).catch(()=>null),null,2));await screenshot('failure').catch(()=>{});}await writeFile(join(folder,'failure.json'),JSON.stringify({passed:checks.length,checks,error:String(error),runtimeErrors},null,2));console.error('Evidence: '+folder);throw error;
}finally{
  // Close only this probe's Edge profile and Vite server, then verify their ports.
  if(ws?.readyState===WebSocket.OPEN){await command('Browser.close').catch(()=>{});ws.close();}
  for(const task of pending.values()){clearTimeout(task.timer);task.reject(Error('Probe closed'));}pending.clear();
  if(browser&&browser.exitCode===null){await Promise.race([new Promise(resolve=>browser.once('exit',resolve)),delay(5000)]);if(browser.exitCode===null){const killer=spawn('taskkill',['/PID',String(browser.pid),'/T','/F'],{stdio:'ignore',windowsHide:true});await new Promise(resolve=>killer.once('exit',resolve));}}
  await server.close();
  for(const port of [webPort,debugPort].filter(Boolean)){let closed=false;for(let i=0;i<50&&!closed;i++){try{await fetch(`http://127.0.0.1:${port}`,{signal:AbortSignal.timeout(200)});await delay(50);}catch{closed=true;}}assert.ok(closed,'Owned port released: '+port);}
  console.log('Owned browser, Vite server and ports released.');
}
