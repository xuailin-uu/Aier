// Database UI acceptance: actual React components with isolated IPC fixtures.
// Windows pnpm entry: pnpm exec node scripts/verify-database-ui.mjs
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
const folder = await createBuildTempDir('database-ui-');
const edge = 'C:\\Program Files (x86)\\Microsoft\\Edge\\Application\\msedge.exe';
assert.ok(existsSync(edge), 'Windows Edge is available');
const fixturePath = '/__database_fixture__.tsx';
const htmlPath = '/__database_fixture__.html';
const fixture = String.raw`
import React from 'react'; import {createRoot} from 'react-dom/client';
import {QueryClient,QueryClientProvider} from '@tanstack/react-query';
import {MemoryRouter} from 'react-router-dom';
import {mockIPC,mockWindows} from '@tauri-apps/api/mocks';
import {WorkspaceProtectionProvider} from '/src/components/shell/WorkspaceProtection.tsx';
import {DatabasePage} from '/src/features/database/DatabasePage.tsx';
import {TextCodeEditor} from '/src/components/editors/TextCodeEditor.tsx';
import {CloudDocumentsEntry} from '/src/features/cloud-documents/index.ts';
import {createLibraryMock} from '/src/features/cloud-documents/library-mock.ts';
import {Toaster} from '/src/components/ui/Sonner.tsx';
import {useDatabasePreferences} from '/src/stores/database-preferences.ts';
import '/src/styles/tokens.css'; import '/src/styles/app.css';
const library=createLibraryMock();
const referenceReady=library.invoke('create_cloud_document',{request:{name:'界面对照',kind:'folder',parentId:null}});
const config={schemaVersion:1,name:'UI MySQL',engine:'mySql',postgresDatabase:null,redisDatabase:null,redis:null,mongo:null,mongoDatabase:null,mongoAuthDatabase:null,host:'127.0.0.1',port:3306,username:'root',note:'隔离界面验证',connectTimeoutSeconds:10,autoConnect:false,visibleDatabases:[],databaseFilterEnabled:false,ssh:null,sshAssetId:null,tlsMode:'disabled',tlsCaCertificate:null,sqliteFileToken:null,sqliteFileName:null,sqliteReadOnly:false};
const connection={id:'aaaaaaaa-bbbb-4ccc-8ddd-eeeeeeeeeeee',createdAt:'2026-11-06T10:00:00Z',updatedAt:'2026-11-06T10:00:00Z',latencyMs:2,sqliteFilePath:null,config,hasPassword:false,state:'connected',lastErrorCode:null};
const columns=['id','name'].map((name,index)=>({name,dataType:index?'text':'integer',nativeType:index?'TEXT':'INTEGER',typeHash:'a'.repeat(64),expressionHash:'a'.repeat(64),nullable:!!index,generated:false,autoIncrement:false,hasDefault:!!index,defaultHash:'a'.repeat(64),collation:null,numericPrecision:null,numericScale:null,maxCharacters:null,editable:true}));
const definition={totalRows:'3',database:'fixture_db',schema:null,table:'people',engine:'InnoDB',schemaHash:'a'.repeat(64),columns,keyColumns:['id'],editable:true,readOnlyReason:null};
const design={engine:'InnoDB',characterSet:'utf8mb4',collation:'utf8mb4_0900_ai_ci',comment:'',columns:columns.map((c,i)=>({sourceName:c.name,name:c.name,dataType:i?'varchar':'int',enumValues:[],length:i?80:null,scale:null,unsigned:false,nullable:!!i,autoIncrement:false,primaryKeyOrder:i?null:1,default:{type:'none'},comment:'',generatedExpression:null,generatedStored:false})),indexes:[{name:'idx_name',kind:'normal',method:'BTREE',columns:[{column:'name',prefixLength:null}],comment:''},{name:'idx_id',kind:'normal',method:'BTREE',columns:[{column:'id',prefixLength:null}],comment:''}],foreignKeys:[{name:'fk_parent',columns:['id'],referencedDatabase:'fixture_db',referencedSchema:null,referencedTable:'parents',referencedColumns:['id'],onDelete:'RESTRICT',onUpdate:'RESTRICT'},{name:'fk_owner',columns:['id'],referencedDatabase:'fixture_db',referencedSchema:null,referencedTable:'owners',referencedColumns:['id'],onDelete:'RESTRICT',onUpdate:'RESTRICT'}]};
window.fixture={starts:[],closes:[],writes:[],calls:[],sql:[],connections:[connection],clipboard:'',rendered:true};
if(new URLSearchParams(location.search).has('attempts')) connection.state='disconnected';
if(new URLSearchParams(location.search).has('sidebar')){
 window.fixture.connections=Array.from({length:40},(_,i)=>({...connection,id:'00000000-0000-4000-8000-'+(i+1).toString(16).padStart(12,'0'),config:{...config,name:'UI MySQL '+String(i+1).padStart(2,'0')}}));
 useDatabasePreferences.setState({favorites:window.fixture.connections.slice(0,30).map(c=>JSON.stringify([c.id,'fixture_db',null,null])),tableColors:{}});
}
window.fixtureEditor=()=>import('/src/components/editors/TextCodeEditor.tsx').then(()=>import('@codemirror/view')).then(({EditorView})=>EditorView.findFromDOM(document.querySelector('.cm-editor')));
Object.defineProperty(navigator,'clipboard',{configurable:true,value:{writeText:async(text)=>{window.fixture.clipboard=text;},readText:async()=>window.fixture.clipboard}});
window.fixtureTheme=(theme)=>{document.documentElement.dataset.theme=theme==='system'?(matchMedia('(prefers-color-scheme: dark)').matches?'dark':'light'):theme;};
const timers=new Set();const later=fn=>{const id=setTimeout(()=>{timers.delete(id);fn();},30);timers.add(id);};
mockWindows('main');
mockIPC(async(command,args)=>{
 window.fixture.calls.push(command);
 if(command==='list_database_connections')return structuredClone(window.fixture.connections);
 if(command==='connect_database'||command==='test_database_connection'){
  await new Promise(resolve=>later(resolve));
  if(window.fixture.allowTest && command==='test_database_connection')return {databases:['fixture_db'],databaseLatencyMs:1,sshLatencyMs:null,latencyMs:1};
  if(command==='connect_database')connection.state='failed';
  throw {code:'database.connection_failed',message:'fixture unavailable',requestId:'fixture'};
 }
 if(command==='cancel_database_connection_test')return null;
 if(command==='list_connection_databases')return ['fixture_db'];
 if(command==='load_database_objects')return {total:args.request.kind==='tables'?1:0,hasMore:false,objects:args.request.kind==='tables'?[{name:'people',details:[]}]:[]};
 if(command==='open_database_session')return {id:crypto.randomUUID(),connectionId:'aaaaaaaa-bbbb-4ccc-8ddd-eeeeeeeeeeee',tabId:args.request.tabId,database:'fixture_db'};
 if(command==='get_database_session_status')return {mode:'autoCommit',state:'idle'};
 if(command==='close_database_session'||command==='ack_database_query')return null;
 if(command==='browse_database_table'){
  const taskId=crypto.randomUUID();
  later(()=>{const values=['Alice','Bob','陈晓'];const rows=values.map((value,i)=>[{type:'integer',value:String(i+1)},{type:'text',value,truncated:false},{type:'text',value:String(i+1).repeat(64),truncated:false}]);
   const payloads=[{type:'started'},{type:'tableInfo',definition},{type:'columns',columns:[...columns.map(c=>({name:c.name,nativeType:c.nativeType})),{name:'__hash',nativeType:'TEXT'}]},{type:'rows',rows},{type:'resultEnd',rows:3,affectedRows:'0'},{type:'terminal',outcome:'completed',rows:3,elapsedMs:1,truncated:false,error:null,sessionClosed:false,transaction:{mode:'autoCommit',state:'idle'},statementsCompleted:1,implicitCommit:false,tableSave:null}];
   payloads.forEach((payload,i)=>args.onEvent.onmessage({taskId,sequence:i+1,resultSetIndex:0,payload}));});return taskId;
 }
 if(command==='start_database_query'){
  const taskId=crypto.randomUUID();window.fixture.sql.push(args.request);const implicit=!!window.fixture.confirmDDL&&args.request.sql.includes('CREATE')&&!args.request.allowImplicitCommit;
  later(()=>{const payload={type:'terminal',outcome:implicit?'failed':'completed',rows:0,elapsedMs:1,truncated:false,error:implicit?{code:'database.implicit_commit_confirmation',message:'fixture DDL confirmation',requestId:'fixture'}:null,sessionClosed:false,transaction:{mode:'autoCommit',state:'idle'},statementsCompleted:implicit?0:1,implicitCommit:implicit,tableSave:null};args.onEvent.onmessage({taskId,sequence:1,resultSetIndex:0,payload});});return taskId;
 }
 if(command==='load_database_table_schema')return {database:'fixture_db',schema:null,table:'people',schemaHash:'a'.repeat(64),design:structuredClone(design)};
 if(command==='load_database_operation_options')return {characterSets:['utf8mb4'],collations:['utf8mb4_0900_ai_ci'],currentCharacterSet:'utf8mb4',currentCollation:'utf8mb4_0900_ai_ci'};
 if(command==='preview_database_table_operation')return {confirmationToken:'preview-token',database:'fixture_db',table:'people',sql:['ALTER TABLE people ADD COLUMN example TEXT','CREATE INDEX ix ON people (name)'],impact:'fixture only',copyData:false};
 if(command==='pick_sqlite_file')return {token:'fixture-file',filePath:'D:\\DeveloperToolbox\\fixture.db',fileName:'fixture.db'};
 if(command==='start_terminal_session'){
  const sessionId=crypto.randomUUID();window.fixture.starts.push({sessionId,paneId:args.request.paneId});
  later(()=>args.onEvent.onmessage({type:'output',taskId:'terminal-task',sessionId,sequence:1,data:'mysql> SELECT 1;\r\nfixture terminal output\r\nmysql> '}));
  return {sessionId,taskId:'terminal-task',initialCwd:null,capabilities:{commandBlocks:false,cwdTracking:false,exitCode:false,bracketedPaste:false}};
 }
 if(command==='close_terminal_session'){window.fixture.closes.push(args.request.sessionId);return null;}
 if(command==='write_terminal_input'){window.fixture.writes.push(args.request.data);return null;}
 if(command==='resize_terminal_session'||command==='acknowledge_terminal_output')return null;
 if(command==='record_ui_performance')return null;
 if(command.startsWith('list_redis')||command.startsWith('list_mongo'))return [];
 return library.invoke(command,args);
},{shouldMockEvents:true});
const root=createRoot(document.getElementById('root'));
window.fixtureUnmount=()=>{root.unmount();for(const timer of timers)clearTimeout(timer);timers.clear();};
Promise.resolve(referenceReady).then(()=>root.render(React.createElement(QueryClientProvider,{client:new QueryClient({defaultOptions:{queries:{retry:false}}})},React.createElement(WorkspaceProtectionProvider,null,React.createElement(MemoryRouter,{initialEntries:['/database']},new URLSearchParams(location.search).has('editor')?React.createElement(TextCodeEditor,{ariaLabel:'隔离代码编辑器',fileName:'fixture.sql',initialValue:'select 1; select 2;',onChange:()=>{},onSave:()=>{},readOnly:new URLSearchParams(location.search).has('readonly')}):new URLSearchParams(location.search).has('reference')?React.createElement(CloudDocumentsEntry):React.createElement(DatabasePage)),React.createElement(Toaster)))));
`;
const server = await createServer({ root, cacheDir: join(folder,'vite'), optimizeDeps: { include: ['sql-formatter'] }, server: {host:'127.0.0.1',port:0}, plugins:[{
  name:'database-isolated-fixture',
  resolveId(id){if(id===fixturePath)return '\0database-fixture.tsx';},
  load(id){if(id==='\0database-fixture.tsx')return fixture;},
  configureServer(vite){vite.middlewares.use(async(req,res,next)=>{if(req.url?.split('?')[0]!==htmlPath)return next();try{const html=await vite.transformIndexHtml(htmlPath,`<!doctype html><html><head><meta charset="utf-8"><title>Environment isolated frontend verification</title></head><body><div id="root" style="position:fixed;inset:0 0 32px"></div><footer id="bottom-status-bar-left-slot"></footer><div id="bottom-status-bar-right-slot"></div><script type="module" src="${fixturePath}"></script></body></html>`);res.setHeader('Content-Type','text/html');res.end(html);}catch(error){next(error);}});},
}] });
const delay=ms=>new Promise(resolve=>setTimeout(resolve,ms));
let browser, ws, sequence=0, debugPort, webPort;
const pending=new Map(), checks=[], runtimeErrors=[], nativeDialogs=[], captureErrors=[];
const pass=name=>{checks.push(name);console.log('PASS '+name);};
async function command(method,params={},timeout=15000){return new Promise((resolve,reject)=>{const id=++sequence;const timer=setTimeout(()=>{pending.delete(id);reject(Error(method+' timed out'));},timeout);pending.set(id,{resolve,reject,timer});ws.send(JSON.stringify({id,method,params}));});}
async function evaluate(expression){const result=await command('Runtime.evaluate',{expression,awaitPromise:true,returnByValue:true});if(result.exceptionDetails)throw Error(result.exceptionDetails.exception?.description??result.exceptionDetails.text);return result.result.value;}
async function wait(expression,timeout=20000){const deadline=Date.now()+timeout;while(Date.now()<deadline){if(await evaluate(expression))return;await delay(50);}throw Error('Timed out: '+expression);}
async function point(expression,button='left'){await wait(`(()=>{const e=${expression};if(!e)return false;const r=e.getBoundingClientRect(),h=document.elementFromPoint(r.x+r.width/2,r.y+r.height/2);return h===e||e.contains(h);})()`);const p=await evaluate(`(()=>{const e=${expression};if(!e)throw Error('Missing click target');const r=e.getBoundingClientRect();return {x:r.x+r.width/2,y:r.y+r.height/2};})()`);await command('Input.dispatchMouseEvent',{type:'mouseMoved',...p});await command('Input.dispatchMouseEvent',{type:'mousePressed',...p,button,clickCount:1});await command('Input.dispatchMouseEvent',{type:'mouseReleased',...p,button,clickCount:1});await delay(80);}
const click=selector=>point(`document.querySelector(${JSON.stringify(selector)})`);
const textButton=(selector,text)=>point(`[...document.querySelectorAll(${JSON.stringify(selector)})].find(e=>e.textContent.trim()===${JSON.stringify(text)})`);
async function activateDatabaseTab(prefix) {
  const target=`[...document.querySelectorAll('.terminal-tab__select')].find(e=>e.title.startsWith(${JSON.stringify(prefix)}))`;
  if(await evaluate(`!!(${target})`)) await point(target);
  else {
    await click('[aria-label="更多数据库标签"]');
    await point(`[...document.querySelectorAll('.database-query-tabs__overflow-menu [role=menuitem]')].find(e=>e.querySelector('span[title]')?.title.startsWith(${JSON.stringify(prefix)}))`);
  }
}

async function key(key,code){await command('Input.dispatchKeyEvent',{type:'keyDown',key,code:key===' '?'Space':key,windowsVirtualKeyCode:code});await command('Input.dispatchKeyEvent',{type:'keyUp',key,code:key===' '?'Space':key,windowsVirtualKeyCode:code});await delay(80);}
async function fill(selector,value){await evaluate(`(()=>{const e=document.querySelector(${JSON.stringify(selector)});const p=e.tagName==='TEXTAREA'?HTMLTextAreaElement.prototype:HTMLInputElement.prototype;Object.getOwnPropertyDescriptor(p,'value').set.call(e,${JSON.stringify(value)});e.dispatchEvent(new Event('input',{bubbles:true}));if(e.classList.contains('cm-textfield'))e.dispatchEvent(new Event('change',{bubbles:true}));})()`);await delay(30);}
async function screenshot(name){if(process.argv.includes('--skip-captures'))return;await delay(250);try{const picture=await command('Page.captureScreenshot',{format:'png',captureBeyondViewport:false,fromSurface:true,optimizeForSpeed:true},15000);await writeFile(join(folder,name+'.png'),Buffer.from(picture.data,'base64'));}catch(error){captureErrors.push({name,error:String(error)});console.log('CAPTURE INCOMPLETE '+name+': '+String(error));}}

async function sidebarDimensions(searchSelector,menuSelector){return evaluate(`(()=>{const measure=e=>{const r=e.getBoundingClientRect(),s=getComputedStyle(e);return {width:r.width,height:r.height,font:s.fontSize,padding:s.padding,gap:s.gap};},search=document.querySelector(${JSON.stringify(searchSelector)}),menu=document.querySelector(${JSON.stringify(menuSelector)});return {search:measure(search),input:measure(search.querySelector('input')),searchIcon:measure(search.querySelector('svg')),menu:measure(menu),menuIcon:measure(menu.querySelector('svg'))};})()`);}
async function sidebarClearDimensions(search){await fill(search+' input','UI');await wait(`!!document.querySelector('${search} .feature-sidebar-search__clear')`);const size=await evaluate(`(()=>{const e=document.querySelector('${search} .feature-sidebar-search__clear'),icon=e.querySelector('svg');return {width:e.offsetWidth,height:e.offsetHeight,icon:icon.getBoundingClientRect().width};})()`);await click(search+' .feature-sidebar-search__clear');await wait(`document.querySelector('${search} input').value===''&&document.activeElement===document.querySelector('${search} input')`);return {width:size.width,height:size.height,icon:size.icon};}
async function tableGaps(){return evaluate(`(()=>{const panel=document.querySelector('.database-query-tabs__data-panel'),bar=document.querySelector('.database-table-data__toolbar'),grid=document.querySelector('.database-table-data .database-results__scroll'),page=document.querySelector('.database-table-data__paging'),r=e=>e.getBoundingClientRect();return [r(bar).top-r(panel).top,r(grid).top-r(bar).bottom,r(page).top-r(grid).bottom,r(panel).bottom-r(page).bottom];})()`);}
async function assertLastDivider(selector){const last=await evaluate(`(()=>{const table=document.querySelector(${JSON.stringify(selector)}),last=[...table.querySelectorAll('tbody tr')].filter(e=>e.getAttribute('aria-hidden')!=='true').at(-1);return {row:getComputedStyle(last).borderBottomWidth,cell:getComputedStyle(last.querySelector('td')).borderBottomWidth};})()`);assert.ok(parseFloat(last.row)>=1||parseFloat(last.cell)>=1,selector+' last real row needs a separator: '+JSON.stringify(last));}
async function assertNeutralPair(add,remove){
  const {root}=await command('DOM.getDocument',{depth:0});
  const nodes=await Promise.all([add,remove].map(selector=>command('DOM.querySelector',{nodeId:root.nodeId,selector})));
  const styles=`e=>{getComputedStyle(e).backgroundColor;for(const animation of e.getAnimations())animation.finish();const s=getComputedStyle(e);return {width:e.offsetWidth,height:e.offsetHeight,color:s.color,background:s.backgroundColor,border:s.borderColor,opacity:s.opacity,outline:s.outline,focusVisible:e.matches(':focus-visible')};}`;
  await command('Input.dispatchMouseEvent',{type:'mouseMoved',x:2,y:2});
  try{for(const state of ['default','hover','active','focus','disabled']){
    // Force CSS states in the renderer; row selection and actual add/remove clicks are tested separately.
    const forcedPseudoClasses=state==='hover'?['hover']:state==='active'?['hover','active']:[];
    await Promise.all(nodes.map(({nodeId})=>command('CSS.forcePseudoState',{nodeId,forcedPseudoClasses})));
    await evaluate(`document.activeElement?.blur();for(const selector of ${JSON.stringify([add,remove])})document.querySelector(selector).disabled=${state==='disabled'}`);
    let pair;
    if(state==='focus'){
      await key('Tab',9);pair=[];
      for(const selector of [add,remove])pair.push(await evaluate(`(()=>{const e=document.querySelector(${JSON.stringify(selector)});e.focus();return (${styles})(e);})()`));
      assert.ok(pair.every(value=>value.focusVisible),'Keyboard focus must be visible');
    }else pair=await evaluate(`(${JSON.stringify([add,remove])}).map(selector=>(${styles})(document.querySelector(selector)))`);
    assert.deepEqual(pair[1],pair[0],remove+' must match add in '+state);
  }}finally{
    await Promise.all(nodes.map(({nodeId})=>command('CSS.forcePseudoState',{nodeId,forcedPseudoClasses:[]})));
    await evaluate(`for(const selector of ${JSON.stringify([add,remove])})document.querySelector(selector).disabled=false`);
  }
}

async function verifyConnectionAttempts() {
  const title = "document.querySelector('.database-tree--connections .database-tree__title[data-kind=connection]')";
  const calls = name => `window.fixture.calls.filter(command=>command===${JSON.stringify(name)}).length`;
  const tests = calls('test_database_connection');
  const connects = calls('connect_database');
  const tabs = '.database-connection-dialog [role=tab]';
  const button = '.database-connection-test-button';
  await wait('!!' + title, 60000);
  await evaluate(title + ".dispatchEvent(new MouseEvent('dblclick', {bubbles:true}))");
  await wait(title + ".textContent.includes('连接失败')");
  assert.equal(await evaluate(connects), 1);
  await point(title + ".closest('.ant-tree-treenode').querySelector('.ant-tree-switcher_close')");
  await wait(connects + '>=2');
  await wait(title + ".closest('.ant-tree-treenode').querySelector('.ant-tree-switcher_close')!==null");
  assert.equal(await evaluate(connects), 2);
  pass('One connection on double click, no retry after status refresh, one new attempt on manual expand');

  await point(title, 'right');
  await textButton('[role=menuitem]', '编辑连接');
  await textButton(tabs, '自定义数据库');
  await wait("document.querySelector('.database-connection-dialog__database-table').textContent.includes('测试连接')");
  assert.equal(await evaluate(tests), 0);
  await click(button);
  await wait("document.querySelector('.database-connection-dialog__database-table').textContent.includes('fixture unavailable')");
  await textButton(tabs, '常规');
  await textButton(tabs, '自定义数据库');
  await wait("document.querySelector('.database-connection-dialog__database-table').textContent.includes('fixture unavailable')");
  assert.equal(await evaluate(tests), 1);
  pass('Editing and switching tabs do not test offline connections or replay failed tests');

  await evaluate("window.fixture.allowTest=true");
  await evaluate("(()=>{const button=document.querySelector('.database-connection-test-button');button.click();button.click();})()");
  await wait("document.querySelector('.database-connection-dialog__database-table').textContent.includes('fixture_db')");
  assert.equal(await evaluate(tests), 2);
  assert.equal(await evaluate(calls('list_connection_databases')), 0);
  assert.equal(await evaluate(connects), 2);
  pass('Rapid clicks during a manual retry run one test and reuse its returned database list');
}

async function verifyRefinements(url) {
  await wait(`!!document.querySelector('.database-connections-overview__row')`,60000);
  const metrics = {};
  const treeTitle = kind => `document.querySelector('.database-tree--connections .database-tree__title[data-kind=${kind}]')`;
  const expand = kind => point(`${treeTitle(kind)}.closest('.ant-tree-treenode').querySelector('.ant-tree-switcher')`);
  const edit = async (sql, selection) => {
    await evaluate(`window.fixtureEditor().then(v=>v.dispatch({changes:{from:0,to:v.state.doc.length,insert:${JSON.stringify(sql)}},selection:${JSON.stringify(selection ?? {anchor:0})}}))`);
    await delay(50);
  };
  const runSelection = async () => {
    const pos=await evaluate(`window.fixtureEditor().then(v=>{const p=v.coordsAtPos(v.state.selection.main.from+2);return {x:p.left+1,y:(p.top+p.bottom)/2};})`);
    await command('Input.dispatchMouseEvent',{type:'mouseMoved',...pos});
    await command('Input.dispatchMouseEvent',{type:'mousePressed',...pos,button:'right',clickCount:1});
    await command('Input.dispatchMouseEvent',{type:'mouseReleased',...pos,button:'right',clickCount:1});
    await wait(`!![...document.querySelectorAll('[role=menuitem]')].find(e=>e.textContent.trim()==='运行此命令')`);
    await textButton('[role=menuitem]','运行此命令');
  };
  if(!process.argv.includes('--query-refinements')) {
  for (const [theme,system] of [['light','light'],['dark','dark'],['system','light'],['system','dark']]) {
    await command('Emulation.setEmulatedMedia',{features:[{name:'prefers-color-scheme',value:system}]});await evaluate(`window.fixtureTheme(${JSON.stringify(theme)})`);
    const alignment=await evaluate(`(()=>{const a=document.querySelector('.database-navigation__menu'),b=document.querySelector('.database-navigation__overview'),r=e=>e.getBoundingClientRect();return {icon:r(a.querySelector('svg')).left-r(b.querySelector('svg')).left,label:r(a.querySelector('svg')).right+parseFloat(getComputedStyle(a).gap)-r(b.querySelector('span')).left};})()`);
    assert.ok(Math.abs(alignment.icon)<.1&&Math.abs(alignment.label)<.1,JSON.stringify(alignment));
    const row='.database-tree__heading';const {root}=await command('DOM.getDocument',{depth:0});const {nodeId}=await command('DOM.querySelector',{nodeId:root.nodeId,selector:row});
    await command('CSS.forcePseudoState',{nodeId,forcedPseudoClasses:['hover']});
    const bg=await evaluate(`getComputedStyle(document.querySelector('${row}')).backgroundColor`);
    for(const selector of ['.database-navigation__overview','[aria-label="新建连接"]','[aria-label="刷新连接树"]']) {
      const hover=await evaluate(`(()=>{const r=document.querySelector(${JSON.stringify(selector)}).getBoundingClientRect();return {x:r.left+r.width/2,y:r.top+r.height/2};})()`);
      await command('Input.dispatchMouseEvent',{type:'mouseMoved',...hover});
      assert.equal(await evaluate(`getComputedStyle(document.querySelector('${row}')).backgroundColor`),bg);
    }
    await command('CSS.forcePseudoState',{nodeId,forcedPseudoClasses:[]});
    metrics[theme+'/'+system]={alignment,bg};
    if(theme!=='system')await screenshot('refine-overview-'+theme+'-'+system);
    pass(`${theme}/${system}: connection navigation aligned; actions retain one selected/hover surface`);
  }
  const widths=await evaluate(`(()=>{const c=[...document.querySelectorAll('.database-connections-overview col')];return {name:c[0].getBoundingClientRect().width,note:c[5].getBoundingClientRect().width};})()`);
  assert.ok(Math.abs(widths.note/widths.name-1.8)<.05,JSON.stringify(widths));metrics.widths=widths;
  await evaluate(`window.fixture.connections.push({...window.fixture.connections[0],id:'bbbbbbbb-bbbb-4ccc-8ddd-eeeeeeeeeeee',config:{...window.fixture.connections[0].config,name:'SQLite local',engine:'sqlite',note:'本地归档'}})`);
  await click('[aria-label="刷新我的连接"]');await wait(`document.querySelectorAll('.database-connections-overview__row').length===2`);
  await click('[aria-label="筛选连接类型"]');await wait(`document.querySelectorAll('[role=option]').length===6`);
  assert.equal(await evaluate(`[...document.querySelectorAll('[role=option]')].filter(e=>e.querySelector('img,svg')).length`),6);
  await textButton('[role=option]','SQLite');await wait(`document.querySelectorAll('.database-connections-overview__row').length===1&&document.querySelector('.database-connections-overview__row').textContent.includes('SQLite local')`);
  await click('[aria-label="搜索连接"]');await fill('[aria-label="搜索我的连接"]','归档');await click('[aria-label="刷新我的连接"]');
  assert.equal(await evaluate(`document.querySelectorAll('.database-connections-overview__row').length`),1);
  await fill('[aria-label="搜索我的连接"]','no match');await wait(`document.querySelector('.database-connections-overview').textContent.includes('没有匹配的连接')`);
  await fill('[aria-label="搜索我的连接"]','');await click('[aria-label="关闭连接搜索"]');await click('[aria-label="筛选连接类型"]');await textButton('[role=option]','全部类型');
  pass('Overview has narrower connection/wider note columns, icon refresh, intersecting search/type filters and explicit empty results');
  await click('.database-connections-overview__row');await expand('connection');await wait(`!!${treeTitle('database')}`);
  await point(treeTitle('database'),'right');await textButton('[role=menuitem]','收藏');
  assert.equal(await evaluate(`!!document.querySelector('.database-tree__favorite')`),false);
  await click('.database-navigation__favorites');await wait(`[...document.querySelectorAll('.database-tree__title[data-kind=database]')].filter(e=>e.getClientRects().length).length===2`);
  await fill('.database-tree__search input','fixture_db');await click('.database-navigation__favorites');await wait(`[...document.querySelectorAll('.database-tree__title[data-kind=database]')].filter(e=>e.getClientRects().length).length===1`);await fill('.database-tree__search input','');
  pass('Favorites expand/collapse persisted database aliases without database-row suffix stars');
  await expand('database');await wait(`!!${treeTitle('tables')}`);await expand('tables');await wait(`!!${treeTitle('table')}`);
  await point(treeTitle('table'),'right');await textButton('[role=menuitem]','新建');await wait(`!!document.querySelector('[aria-label="新建数据库对象"]')`);
  const creation=await evaluate(`[...document.querySelector('[aria-label="新建数据库对象"]').querySelectorAll('[role=menuitem]')].map(e=>e.textContent.trim())`);
  assert.deepEqual(creation,['新建表','新建索引','新建视图','新建函数']);
  await textButton('[role=menuitem]','新建索引');await wait(`!!document.querySelector('.database-definition-dialog .cm-editor')`,60000);
  assert.ok(await evaluate(`document.querySelector('.database-definition-dialog .cm-content').textContent.includes('ON \u0060fixture_db\u0060.\u0060people\u0060')`));
  await click('.text-code-editor__search-toggle');await wait(`!!document.querySelector('.cm-search')`);await key('Escape',27);
  assert.equal(await evaluate(`!!document.querySelector('.database-definition-dialog')&&!document.querySelector('.cm-search')`),true);await click('[aria-label="关闭对象定义"]');
  pass('Nested new menu exposes engine-supported objects; index SQL targets the selected table; search Escape retains the definition dialog');
  await point(treeTitle('table'),'right');await textButton('[role=menuitem]','颜色');await textButton('[role=menuitemcheckbox]','青色');await point(treeTitle('connection'));
  for(const [theme,system] of [['light','light'],['dark','dark'],['system','light'],['system','dark']]) {
    await command('Emulation.setEmulatedMedia',{features:[{name:'prefers-color-scheme',value:system}]});await evaluate(`window.fixtureTheme(${JSON.stringify(theme)})`);
    const color=await evaluate(`(()=>{const t=${treeTitle('table')},r=t.closest('.ant-tree-treenode');return {row:getComputedStyle(r).backgroundColor,sidebar:getComputedStyle(document.querySelector('.database-page__sidebar')).backgroundColor,swatch:!!t.querySelector('.menu-color-swatch')};})()`);
    assert.notEqual(color.row,color.sidebar);assert.notEqual(color.row,'rgba(0, 0, 0, 0)');assert.equal(color.swatch,false);metrics[theme+'/'+system].color=color;
  }
  pass('Table colors fill the entire menu row in all four theme resolutions; suffix color tags are removed');
  await point(treeTitle('table'),'right');await textButton('[role=menuitem]','查看表内容');await wait(`!!document.querySelector('.database-table-data .database-results__cell')`);
  const order=await evaluate(`[...document.querySelectorAll('.database-table-data__toolbar button[aria-label]')].map(e=>e.getAttribute('aria-label'))`);
  assert.ok(order.indexOf('搜索表数据')<order.indexOf('新增行'));assert.ok(order.indexOf('列')<order.indexOf('刷新'));
  assert.equal(await evaluate(`document.querySelector('.database-table-data__new-query').textContent`),'新建查询');assert.ok(await evaluate(`document.querySelector('.database-table-data__new-query').offsetWidth>80`));assert.equal(await evaluate(`!!document.querySelector('.database-table-data__new-query .lucide-play')`),true);
  await screenshot('refine-table-actions');
  await click('[aria-label="新建查询"]');await wait(`!!document.querySelector('.database-query-toolbar__editor')&&!!document.querySelector('.cm-content')`,60000);
  } else {
    await click('.database-connections-overview__row');await point(treeTitle('connection'),'right');await textButton('[role=menuitem]','新建查询');await wait(`!!document.querySelector('.cm-content')`,60000);
  }
  for(const width of [1280,960]) {
    await command('Emulation.setDeviceMetricsOverride',{width,height:720,deviceScaleFactor:1,mobile:false});await delay(150);
    const sizes=await evaluate(`(()=>{const a=[...document.querySelectorAll('.database-query-toolbar button')],p=[...document.querySelectorAll('.database-query-pane')];return {height:a.map(e=>e.getBoundingClientRect().height),top:a.map(e=>e.getBoundingClientRect().top),split:p.map(e=>e.getBoundingClientRect().height),sqlTitle:!!document.querySelector('.database-query-editor__heading'),close:[...document.querySelectorAll('button')].some(e=>e.textContent==='关闭会话')};})()`);
    assert.ok(sizes.height.every(h=>h===32));assert.ok(Math.max(...sizes.top)-Math.min(...sizes.top)<1,JSON.stringify(sizes));assert.ok(Math.abs(sizes.split[0]-sizes.split[1])<2,JSON.stringify(sizes));assert.equal(sizes.sqlTitle,false);assert.equal(sizes.close,false);metrics['query-'+width]=sizes;
  }
  await command('Emulation.setDeviceMetricsOverride',{width:1280,height:720,deviceScaleFactor:1,mobile:false});
  pass('Table actions reordered with Play + label; query tools aligned at 32px and editor/results split equally at both desktop sizes');
  await edit('select 1 as value; select 2 as value;',{anchor:0,head:17});await runSelection();await wait(`window.fixture.sql.length===1&&!document.querySelector('.database-query-toolbar__actions .button--primary').disabled`);assert.equal(await evaluate(`window.fixture.sql[0].sql`),'select 1 as value');
  await edit('select 100; CREATE TABLE sample(id int); select 200;',{anchor:12,head:40});await evaluate(`window.fixture.confirmDDL=true`);await runSelection();await wait(`!!document.querySelector('[role=alertdialog]')`);
  await textButton('[role=alertdialog] button','确认执行');await wait(`window.fixture.sql.length===3`);
  const statements=await evaluate(`window.fixture.sql.slice(1).map(x=>({sql:x.sql,allow:x.allowImplicitCommit}))`);assert.equal(statements[0].sql,statements[1].sql);assert.equal(statements[1].allow,true);assert.equal(await evaluate(`document.querySelector('.cm-content').textContent.includes('select 100;')`),true);await evaluate(`window.fixture.confirmDDL=false`);
  pass('Selected SQL alone reaches typed IPC; implicit-commit confirmation retries the same selection without replacing the editor document');
  await edit("select id,name from people where name='select from text' order by id;");await click('[aria-label="SQL 美化"]');await wait(`document.querySelector('[aria-label="SQL 美化"]').getAttribute('aria-busy')==='false'`);
  const formatted=await evaluate(`window.fixtureEditor().then(v=>v.state.doc.toString())`);assert.ok(formatted.includes('\n'));assert.ok(formatted.includes("'select from text'"));await click('[aria-label="撤销 SQL 编辑"]');await wait(`document.querySelector('.cm-content').textContent.startsWith('select id,name')`);
  await evaluate(`document.querySelector('[aria-label="SQL 美化"]').click();window.fixtureEditor().then(v=>v.dispatch({changes:{from:0,to:v.state.doc.length,insert:'select 999;'}}))`);await wait(`document.querySelector('[aria-label="SQL 美化"]').getAttribute('aria-busy')==='false'`);assert.equal(await evaluate(`window.fixtureEditor().then(v=>v.state.doc.toString())`),'select 999;');
  pass('Real formatter Worker formats SQL, preserves literals, supports undo and rejects stale asynchronous output');
  for(const [theme,system] of [['light','light'],['dark','dark'],['system','light'],['system','dark']]) {
    await command('Emulation.setEmulatedMedia',{features:[{name:'prefers-color-scheme',value:system}]});await evaluate(`window.fixtureTheme(${JSON.stringify(theme)})`);
    await assertNeutralPair('.database-query-toolbar__editor [aria-label="复制 SQL"]','.database-query-toolbar__editor [aria-label="搜索 SQL"]');
    pass(`${theme}/${system}: SQL copy/search buttons match across default, hover, active, focus-visible and disabled states`);
  }
  await edit('cat Cat cat\ncat');await verifySearch('[aria-label="搜索 SQL"]');await screenshot('refine-query-search');
  const retained=await evaluate(`window.fixtureEditor().then(v=>v.state.doc.toString())`);
  for(let i=0;i<8;i++)await click('.database-query-toolbar [aria-label="新建查询"]');
  await click('[aria-label="更多数据库标签"]');await wait(`document.querySelectorAll('.database-query-tabs__overflow-menu [role=menuitem]').length>0`);
  const hidden=await evaluate(`document.querySelector('.database-query-tabs__overflow-menu [role=menuitem]').textContent.trim()`);await textButton('.database-query-tabs__overflow-menu [role=menuitem]',hidden);
  assert.equal(await evaluate(`document.querySelector('.database-query-tabs__item.is-active .terminal-tab__select').textContent.trim()`),hidden);
  assert.ok(await evaluate(`[...document.querySelectorAll('.database-query-tabs__item')].every(e=>e.getBoundingClientRect().width>=144)`));
  await click('.database-navigation__overview');await wait(`!!document.querySelector('.database-connections-overview')`);assert.ok(await evaluate(`document.querySelectorAll('.database-query-tabs__item').length>0`));
  pass('Overflow menu switches hidden tabs into readable visible slots; My Connections returns to overview while retaining work tabs');
  await screenshot('refine-tabs-overview');
  await evaluate('window.fixtureUnmount()');await command('Page.navigate',{url:url+'?editor=1'});await wait(`!!document.querySelector('.text-code-editor__search-toggle')`,60000);await edit('cat Cat cat\ncat');await verifySearch('.text-code-editor__search-toggle');
  await evaluate('window.fixtureUnmount()');await command('Page.navigate',{url:url+'?editor=1&readonly=1'});await wait(`!!document.querySelector('.text-code-editor__search-toggle')`,60000);await click('.text-code-editor__search-toggle');await wait(`!!document.querySelector('.cm-search')`);
  assert.equal(await evaluate(`!!document.querySelector('.cm-search input[name=replace],.cm-search button[name=replaceAll]')`),false);assert.equal(await evaluate(`getComputedStyle(document.querySelector('.cm-search')).gridTemplateColumns.split(' ').length`),2);
  await screenshot('refine-readonly-search');
  pass('Shared editor fallback toolbar uses the same floating search and replacement controls; read-only code omits replacement');
  assert.deepEqual(runtimeErrors,[]);
  await writeFile(join(folder,'refinements.json'),JSON.stringify({passed:checks.length,failed:0,checks,metrics,retained,captureErrors,webPort,debugPort,environment:'Windows Edge headless; actual React components and SQL Worker; isolated typed IPC fixtures'},null,2));console.log(JSON.stringify({passed:checks.length,failed:0,folder}));
}

async function verifySidebarLayout() {
  await wait(`!!document.querySelector('.database-connections-overview__row')`,60000);
  const metrics={themes:{}};
  metrics.columns=await evaluate(`(()=>{const cols=document.querySelectorAll('.database-connections-overview col');return {name:cols[0].getBoundingClientRect().width,note:cols[5].getBoundingClientRect().width};})()`);
  assert.equal(metrics.columns.name,160);assert.equal(metrics.columns.note,288);
  assert.equal(await evaluate(`!!document.querySelector('.database-tree__heading small')`),false);
  pass('Connection count removed; name column doubled to 160px while note remains 288px');
  await click('.database-navigation__favorites');
  const region=kind=>`.database-tree--${kind}`;
  const scrolls=()=>evaluate(`['favorites','connections'].map(kind=>document.querySelector('.database-tree--'+kind+' .ant-tree-list-holder').scrollTop)`);
  const heights=()=>evaluate(`['favorites','connections'].map(kind=>document.querySelector('.database-tree--'+kind).getBoundingClientRect().height)`);
  const headings=()=>evaluate(`['.database-navigation__favorites','.database-tree__heading'].map(s=>document.querySelector(s).getBoundingClientRect().top)`);
  async function wheel(kind,deltaY){
    const p=await evaluate(`(()=>{const r=document.querySelector('${region(kind)}').getBoundingClientRect();return {x:r.left+r.width/2,y:r.top+r.height/2};})()`);
    await command('Input.dispatchMouseEvent',{type:'mouseMoved',...p});
    await command('Input.dispatchMouseEvent',{type:'mouseWheel',...p,deltaY,deltaX:0});
    await delay(150);
  }
  await wait(`['favorites','connections'].every(kind=>document.querySelector('.database-tree--'+kind+' .ant-tree-list-scrollbar-thumb'))`);
  const initialHeadings=await headings();metrics.heights=await heights();
  await wheel('favorites',228);
  await wait(`document.querySelector('.database-tree--favorites .ant-tree-list-holder').scrollTop>0`);
  const favoriteScroll=await scrolls();assert.ok(favoriteScroll[0]>0);assert.equal(favoriteScroll[1],0);
  await wheel('connections',228);
  await wait(`document.querySelector('.database-tree--connections .ant-tree-list-holder').scrollTop>0`);
  const bothScrolls=await scrolls();assert.equal(bothScrolls[0],favoriteScroll[0]);assert.ok(bothScrolls[1]>0);
  assert.deepEqual(await headings(),initialHeadings);metrics.scrolls=bothScrolls;
  pass('Favorites and connections scroll independently with fixed section headers');
  for(const [theme,system] of [['light','light'],['dark','dark'],['system','light'],['system','dark']]){
    await command('Emulation.setEmulatedMedia',{features:[{name:'prefers-color-scheme',value:system}]});
    await evaluate(`window.fixtureTheme(${JSON.stringify(theme)})`);
    const snapshot={};
    for(const kind of ['favorites','connections']){
      await wheel(kind,1);
      const selector=region(kind)+' .ant-tree-list-holder-inner > .ant-tree-treenode';
      const {root}=await command('DOM.getDocument',{depth:0});
      const {nodeId}=await command('DOM.querySelector',{nodeId:root.nodeId,selector});
      snapshot[kind]={};
      for(const state of ['default','hover','active']){
        await command('CSS.forcePseudoState',{nodeId,forcedPseudoClasses:state==='default'?[]:state==='hover'?['hover']:['hover','active']});
        const geometry=await evaluate(`(()=>{const r=document.querySelector('${region(kind)}'),row=r.querySelector('.ant-tree-list-holder-inner > .ant-tree-treenode'),thumb=r.querySelector('.ant-tree-list-scrollbar-thumb'),s=getComputedStyle(thumb),track=thumb.parentElement;return {gap:thumb.getBoundingClientRect().left+parseFloat(s.borderLeftWidth)-row.getBoundingClientRect().right,track:track.getBoundingClientRect().width,visibleThumb:thumb.getBoundingClientRect().width-parseFloat(s.borderLeftWidth),background:getComputedStyle(row).backgroundColor,thumb:s.backgroundColor};})()`);
        assert.ok(Math.abs(geometry.gap-2)<.2,kind+' '+state+': '+JSON.stringify(geometry));
        assert.equal(geometry.visibleThumb,8);snapshot[kind][state]=geometry;
      }
      await command('CSS.forcePseudoState',{nodeId,forcedPseudoClasses:[]});
    }
    metrics.themes[theme+'/'+system]=snapshot;
    pass(`${theme}/${system}: both scrollbars retain 2px row gap and 8px visible thumb in default, hover and active states`);
  }
  const beforeCollapse=await scrolls();
  await click('.database-navigation__favorites');await delay(100);
  assert.equal((await heights())[0],0);assert.ok((await heights())[1]>metrics.heights[1]);
  await click('.database-navigation__favorites');await delay(100);
  assert.deepEqual(await scrolls(),beforeCollapse);
  pass('Collapsing favorites releases its height and reopening preserves each list scroll position');
  await fill('.database-tree__search input','no matching database');
  await wait(`!!document.querySelector('.database-tree--connections .database-tree__empty')`);
  assert.ok(await evaluate(`document.querySelector('.database-tree--favorites').textContent.includes('没有匹配的收藏数据库')`));
  await fill('.database-tree__search input','');
  await wait(`!!document.querySelector('.database-tree--connections .database-tree__title[data-kind=connection]')`);
  pass('Shared search filters both independent lists and restores their contents');
  await command('Emulation.setEmulatedMedia',{features:[{name:'prefers-color-scheme',value:'light'}]});await evaluate(`window.fixtureTheme('light')`);
  await screenshot('independent-sidebar-scrollbars');
  assert.deepEqual(runtimeErrors,[]);
  await writeFile(join(folder,'sidebar-layout.json'),JSON.stringify({passed:checks.length,failed:0,checks,metrics,captureErrors,folder,webPort,debugPort,environment:'Windows Edge headless; production components; 40 isolated connections and 30 favorites; no real database'},null,2));
  console.log(JSON.stringify({passed:checks.length,failed:0,folder}));
}

async function verifySearch(toggle) {
  const geometry=await evaluate(`(()=>{const e=document.querySelector('.cm-editor'),s=e.querySelector('.cm-scroller');return {height:s.getBoundingClientRect().height,width:e.getBoundingClientRect().width};})()`);
  await click(toggle);await wait(`!!document.querySelector('.cm-search')`);
  const size=await evaluate(`(()=>{const p=document.querySelector('.cm-panels-top'),s=document.querySelector('.cm-scroller'),b=[...document.querySelectorAll('.cm-search button.cm-button')].filter(e=>getComputedStyle(e).display!=='none');return {height:s.getBoundingClientRect().height,panel:p.getBoundingClientRect().width,widths:b.map(e=>e.getBoundingClientRect().width),heights:b.map(e=>e.getBoundingClientRect().height),close:getComputedStyle(document.querySelector('.cm-search button[name=close]')).display,defaults:[...document.querySelectorAll('.cm-search-option input')].map(e=>e.checked)};})()`);
  assert.equal(size.height,geometry.height);assert.ok(size.panel<=Math.max(192,geometry.width/4)+1);assert.ok(Math.max(...size.widths)-Math.min(...size.widths)<1);assert.ok(size.heights.every(h=>h===28));assert.equal(size.close,'none');assert.deepEqual(size.defaults,[false,false]);
  if(toggle==='[aria-label="搜索 SQL"]')await screenshot('refine-sql-search-open');
  await fill('.cm-search input[name=search]','cat');await fill('.cm-search input[name=replace]','dog');await click('.cm-search input[name=case]');await click('.cm-search button[name=replaceAll]');
  assert.equal(await evaluate(`window.fixtureEditor().then(v=>v.state.doc.toString())`),'dog Cat dog\ndog');
  await click('.cm-search input[name=case]');await click('.cm-search input[name=re]');await fill('.cm-search input[name=search]','d.g');await fill('.cm-search input[name=replace]','fox');await click('.cm-search button[name=replaceAll]');
  assert.equal(await evaluate(`window.fixtureEditor().then(v=>v.state.doc.toString())`),'fox Cat fox\nfox');
  await fill('.cm-search input[name=search]','[');await wait(`document.querySelector('.cm-search input[name=search]').getAttribute('aria-invalid')==='true'`);assert.equal(await evaluate(`document.querySelector('.cm-search button[name=replaceAll]').disabled`),true);
  await click('.database-query-toolbar__editor [aria-expanded=true],.text-code-editor__search-toggle[aria-expanded=true]');await wait(`!document.querySelector('.cm-search')`);
  await click(toggle);await wait(`!!document.querySelector('.cm-search')`);assert.equal(await evaluate(`document.querySelector('.cm-search input[name=search]').value`),'[');await key('Escape',27);await wait(`!document.querySelector('.cm-search')`);
  pass('Floating search preserves editor height, equal buttons, independent case/regex toggles, replace-all, invalid-regex feedback and close/reopen state');
}

try{
  await server.listen();webPort=server.httpServer.address().port;
  const url=`http://127.0.0.1:${webPort}${htmlPath}${process.argv.includes('--sidebar-layout')?'?sidebar=1':process.argv.includes('--connection-attempts')?'?attempts=1':''}`;
  browser=spawn(edge,['--headless=new','--disable-gpu','--no-first-run','--no-default-browser-check','--remote-debugging-address=127.0.0.1','--remote-debugging-port=0',`--user-data-dir=${join(folder,'edge')}`,url],{stdio:'ignore',windowsHide:true});
  browser.on('error',error=>runtimeErrors.push(error.message));
  let portText;for(let i=0;i<200&&!portText;i++){try{portText=await readFile(join(folder,'edge','DevToolsActivePort'),'utf8');}catch{await delay(50);}}
  assert.ok(portText,'Owned Edge debugging endpoint started');debugPort=Number(portText.split('\n')[0]);
  const target=(await(await fetch(`http://127.0.0.1:${debugPort}/json/list`,{signal:AbortSignal.timeout(5000)})).json()).find(page=>page.type==='page'&&page.url.startsWith(url));assert.ok(target,'Owned fixture page found');
  ws=new WebSocket(target.webSocketDebuggerUrl);
  ws.addEventListener('message',event=>{const r=JSON.parse(event.data);const task=pending.get(r.id);if(task){pending.delete(r.id);clearTimeout(task.timer);r.error?task.reject(Error(r.error.message)):task.resolve(r.result);}else if(r.method==='Page.javascriptDialogOpening'){nativeDialogs.push(r.params.type);void command('Page.handleJavaScriptDialog',{accept:false});}else if(r.method==='Runtime.exceptionThrown')runtimeErrors.push(r.params.exceptionDetails.exception?.description??r.params.exceptionDetails.text);});
  await new Promise((resolve,reject)=>{ws.addEventListener('open',resolve,{once:true});ws.addEventListener('error',reject,{once:true});});
  await command('Runtime.enable');await command('Page.enable');await command('DOM.enable');await command('CSS.enable');
  await command('Emulation.setDeviceMetricsOverride',{width:1280,height:720,deviceScaleFactor:1,mobile:false});

  if (process.argv.includes('--connection-attempts')) {
    await verifyConnectionAttempts();
    assert.deepEqual(runtimeErrors, []);
  } else if (process.argv.includes('--sidebar-layout')) {
    await verifySidebarLayout();
  } else if (process.argv.includes('--refinements') || process.argv.includes('--query-refinements')) {
    await verifyRefinements(url);
  } else if (process.argv.includes('--audit-components')) {
    await wait(`!!document.querySelector('.database-connections-overview__row')`,60000);
    const dimensions=()=>evaluate(`(()=>{const db=!!document.querySelector('.database-page'),q=s=>document.querySelector(s),search=q(db?'.database-tree__search':'.cloud-documents__search'),menu=q(db?'.database-navigation__menu':'.cloud-documents__home-link'),rect=e=>({height:e.getBoundingClientRect().height,width:e.getBoundingClientRect().width,font:getComputedStyle(e).fontSize,padding:getComputedStyle(e).padding});return {search:rect(search),searchIcon:rect(search.querySelector('svg')),menu:rect(menu),menuIcon:rect(menu.querySelector('svg'))};})()`);
    const database=await dimensions();
    database.clear=await sidebarClearDimensions('.database-tree__search');
    await point(`document.querySelector('.database-tree__title[data-kind=connection]').closest('.ant-tree-treenode').querySelector('.ant-tree-switcher')`);await wait(`!!document.querySelector('.database-tree__title[data-kind=database]')`);
    await point(`document.querySelector('.database-tree__title[data-kind=database]').closest('.ant-tree-treenode').querySelector('.ant-tree-switcher')`);await wait(`!!document.querySelector('.database-tree__title[data-kind=tables]')`);
    await point(`document.querySelector('.database-tree__title[data-kind=tables]').closest('.ant-tree-treenode').querySelector('.ant-tree-switcher')`);await wait(`!!document.querySelector('.database-tree__title[data-kind=table]')`);
    const tree=await evaluate(`(()=>{const e=document.querySelector('.database-tree__title[data-kind=table]'),r=e.closest('.ant-tree-treenode');return {row:r.getBoundingClientRect().height,indent:r.querySelector('.ant-tree-indent-unit').getBoundingClientRect().width,icon:e.querySelector('svg').getBoundingClientRect().width};})()`);
    await point(`document.querySelector('.database-tree__title[data-kind=table]')`,'right');await textButton('[role=menuitem]','查看表内容');await wait(`!!document.querySelector('.database-table-data .database-results__cell')`);
    const table=await evaluate(`(()=>{const panel=document.querySelector('.database-query-tabs__panel'),bar=document.querySelector('.database-table-data__toolbar'),grid=document.querySelector('.database-table-data .database-results__scroll'),page=document.querySelector('.database-table-data__paging'),r=e=>e.getBoundingClientRect(),last=grid.querySelector('tbody tr:last-child');return {gaps:[r(bar).top-r(panel).top,r(grid).top-r(bar).bottom,r(page).top-r(grid).bottom,r(panel).bottom-r(page).bottom],lastRowBorder:getComputedStyle(last).borderBottomWidth,lastCellBorder:getComputedStyle(last.querySelector('td')).borderBottomWidth};})()`);
    await point(`document.querySelector('.database-tree__title[data-kind=table]')`,'right');await textButton('[role=menuitem]','设计表');await wait(`!!document.querySelector('.database-table-designer__column-row')`);await click('.database-table-designer__column-row');
    const field=await evaluate(`(()=>{const plus=document.querySelector('[aria-label=新增字段]'),minus=document.querySelector('[aria-label=删除字段]');return {plus:getComputedStyle(plus).color,minus:minus?getComputedStyle(minus).color:null,lastCellBorder:getComputedStyle(document.querySelector('[aria-label=字段定义] tbody tr:last-child td')).borderBottomWidth};})()`);
    const removals={};for(const [tab,add,remove] of [['索引','新增索引','删除索引'],['外键','新增外键','删除外键']]){await textButton('.database-table-designer__navigation [role=tab]',tab);await click('[aria-label="'+add+'"]');await point(`document.querySelector('.database-table-designer__category[data-state=active] tbody tr')`);removals[tab]=await evaluate(`!!document.querySelector('.database-table-designer__toolbar [aria-label="${remove}"]')`);}
    await screenshot('component-audit-database');await evaluate('window.fixtureUnmount()');await command('Page.navigate',{url:url+'?reference=1'});await wait(`!!document.querySelector('.cloud-documents-home__data-row')`,60000);const cloud=await dimensions();await screenshot('component-audit-cloud');
    cloud.clear=await sidebarClearDimensions('.cloud-documents__search');assert.deepEqual(database.clear,cloud.clear);
    const evidence={database,cloud,tree,table,field,removals};await writeFile(join(folder,'component-audit.json'),JSON.stringify(evidence,null,2));console.log(JSON.stringify({audit:true,folder,...evidence}));
  } else {
  await wait(`!!document.querySelector('.database-connections-overview__row')`,60000);
  const baseline=await evaluate(`(()=>{const sidebar=document.querySelector('.database-page__sidebar').getBoundingClientRect(),row=document.querySelector('.database-connections-overview__row');return {sidebar:sidebar.width,row:row.getBoundingClientRect().height,padding:getComputedStyle(document.querySelector('.database-connections-overview')).padding,cellPadding:getComputedStyle(row.querySelector('td')).padding,headColor:getComputedStyle(document.querySelector('.database-connections-overview th')).color,toolbarHeight:document.querySelector('.database-connections-overview__toolbar .button').getBoundingClientRect().height};})()`);
  assert.equal(baseline.sidebar,288);assert.equal(baseline.row,52);assert.equal(baseline.padding,'20px');pass('Default database split width 18rem; cloud-sized 52px overview rows and 20px content padding');
  baseline.controls={};
  for(const [theme,system] of [['light','light'],['dark','dark'],['system','light'],['system','dark']]){
    await command('Emulation.setEmulatedMedia',{features:[{name:'prefers-color-scheme',value:system}]});await evaluate(`window.fixtureTheme(${JSON.stringify(theme)})`);
    await click('.database-connections-overview__row');await delay(180);
    const before=await evaluate(`getComputedStyle(document.querySelector('.database-connections-overview__row')).backgroundColor`);
    await point(`document.querySelector('.database-connections-overview__row')`);
    assert.equal(await evaluate(`getComputedStyle(document.querySelector('.database-connections-overview__row')).backgroundColor`),before);
    await screenshot('overview-'+theme+'-'+system);pass(`${theme}/${system}: overview selected surface survives hover`);
    for(const density of ['comfortable','compact']){await evaluate(`document.documentElement.dataset.density=${JSON.stringify(density)}`);const dimensions=await sidebarDimensions('.database-tree__search','.database-navigation__menu');assert.equal(dimensions.search.height,density==='compact'?32:36);assert.equal(dimensions.input.font,'13px');assert.equal(dimensions.searchIcon.width,16);assert.equal(dimensions.menu.font,'14px');assert.equal(dimensions.menuIcon.width,19);baseline.controls[theme+'/'+system+'/'+density]=dimensions;}
    await evaluate(`document.documentElement.dataset.density='comfortable'`);
  }
  await assertLastDivider('.database-connections-overview table');pass('Connection overview retains a separator below the last real row');
  baseline.clear=await sidebarClearDimensions('.database-tree__search');assert.deepEqual(baseline.clear,{width:24,height:24,icon:14});pass('Filled sidebar search has one 24px clear action with a 14px icon and returns focus to its input');
  await click('[aria-label="UI MySQL 更多"]');await wait(`!!document.querySelector('[role=menuitem]')`);assert.equal(await evaluate(`[...document.querySelectorAll('[role=menuitem]')].at(-1).textContent`),'删除连接');await key('Escape',27);pass('Overview more menu exposes the same actions and ends with delete');
  await click('.database-tree__heading [aria-label="新建连接"]');await wait(`!!document.querySelector('.database-connection-dialog')`);
  const controlHeights=()=>evaluate(`(()=>{const panel=document.querySelector('.database-connection-dialog [role=tabpanel]:not([hidden])');return [...panel.querySelectorAll('input:not([type=checkbox]):not([type=radio]),[data-slot=select-trigger]')].filter(e=>e.getBoundingClientRect().height>0).map(e=>e.getBoundingClientRect().height);})()`);
  assert.ok((await controlHeights()).every(height=>height===32));
  const auth=await evaluate(`(()=>{const u=[...document.querySelectorAll('.database-connection-dialog label.field-label')].find(e=>e.firstChild?.textContent==='用户名')?.querySelector('input'),p=document.querySelector('#database-password');return [u.getBoundingClientRect().y,p.getBoundingClientRect().y];})()`);assert.equal(auth[0],auth[1]);
  const footer=await evaluate(`(()=>{const d=document.querySelector('.database-connection-dialog'),buttons=[...d.querySelectorAll('.dialog-actions .button')];return {heights:buttons.map(e=>e.getBoundingClientRect().height),test:buttons[0].getBoundingClientRect().x,toggle:d.querySelector('.database-connection-dialog__test-actions .database-connection-dialog__toggle').getBoundingClientRect().x,gap:d.querySelector('[role=tablist]').getBoundingClientRect().top-d.querySelector('.dialog-heading').getBoundingClientRect().bottom};})()`);
  assert.ok(footer.heights.every(height=>height===32));assert.ok(footer.toggle>footer.test);assert.ok(footer.gap<=8);pass('MySQL username/password aligned; footer buttons 32px; auto-connect beside test; compact heading gap');
  await textButton('.database-connection-dialog [role=tab]','高级');await click('.database-connection-dialog [data-connection-section=advanced] input[type=checkbox]');
  await wait(`document.querySelectorAll('.database-connection-dialog__auth [role=radio]').length===2`);
  assert.equal(await evaluate(`(()=>{const r=[...document.querySelectorAll('.database-connection-dialog__auth [role=radio]')];return r[0].getBoundingClientRect().y===r[1].getBoundingClientRect().y;})()`),true);
  await click('[aria-label="SSH 私钥验证"]');await wait(`!!document.querySelector('.database-connection-dialog__ssh textarea')`);pass('SSH auth uses horizontal accessible radios and switches to private-key fields');
  await textButton('.database-connection-dialog [role=tab]','常规');
  for(const engine of ['PostgreSQL','MongoDB','Redis','SQLite']){
    await textButton('.database-connection-dialog__engines [role=radio]',engine);assert.ok((await controlHeights()).every(height=>height===32));
    if(engine==='MongoDB'){await evaluate(`document.querySelector('[aria-label="MongoDB 验证方式"]').focus()`);await key('ArrowDown',40);await wait(`document.querySelector('[aria-label="MongoDB 验证方式"]').getAttribute('aria-expanded')==='true'`);await key('End',35);await key('Enter',13);await wait(`!!document.querySelector('#database-password')`);}
    if(engine==='Redis'){await evaluate(`document.querySelector('[aria-label="Redis 验证方式"]').focus()`);await key('ArrowDown',40);await wait(`document.querySelector('[aria-label="Redis 验证方式"]').getAttribute('aria-expanded')==='true'`);await key('End',35);await key('Enter',13);await wait(`!!document.querySelector('#database-password')`);}
    if(engine==='SQLite'){assert.equal(await evaluate(`(()=>{const a=document.querySelector('[aria-label="选择 SQLite 数据库文件"]'),b=document.querySelector('[aria-label="新建 SQLite 数据库文件"]');return a.parentElement===b.parentElement&&b.getBoundingClientRect().x>a.getBoundingClientRect().x&&!!b.title;})()`),true);await click('[aria-label="新建 SQLite 数据库文件"]');await wait(`document.querySelector('#database-sqlite-file').value.includes('fixture.db')`);}
    await screenshot('connection-'+engine);pass(`${engine}: actual configuration form controls and type-specific interactions`);
  }
  await click('[aria-label="关闭连接配置"]');await wait(`!document.querySelector('.database-connection-dialog')`);
  // Expand through the real Ant Tree and verify destructive menu ordering.
  await point(`document.querySelector('.database-tree__title[data-kind=connection]').closest('.ant-tree-treenode').querySelector('.ant-tree-switcher')`);await wait(`!!document.querySelector('.database-tree__title[data-kind=database]')`);
  await point(`document.querySelector('.database-tree__title[data-kind=database]')`,'right');await wait(`!!document.querySelector('[role=menuitem]')`);assert.equal(await evaluate(`[...document.querySelectorAll('[role=menuitem]')].at(-1).textContent`),'删除数据库');await key('Escape',27);pass('Database context menu puts deletion last');
  await point(`document.querySelector('.database-tree__title[data-kind=database]').closest('.ant-tree-treenode').querySelector('.ant-tree-switcher')`);
  await wait(`!!document.querySelector('.database-tree__title[data-kind=tables]')`);
  await point(`document.querySelector('.database-tree__title[data-kind=tables]').closest('.ant-tree-treenode').querySelector('.ant-tree-switcher')`);
  await wait(`!!document.querySelector('.database-tree__title[data-kind=table]')`);
  assert.equal(await evaluate(`document.querySelector('.database-tree__title[data-kind=table]').getBoundingClientRect().height`),36);
  await point(`document.querySelector('.database-tree__title[data-kind=table]')`,'right');assert.equal(await evaluate(`[...document.querySelectorAll('[role=menuitem]')].at(-1).textContent`),'删除表');
  await textButton('[role=menuitem]','颜色');await wait(`document.querySelectorAll('.menu-color-item').length===6`);await textButton('[role=menuitemcheckbox]','青色');
  await point(`document.querySelector('.database-tree__title[data-kind=table]')`,'right');await textButton('[role=menuitem]','颜色');
  const palette=await evaluate(`(()=>{const c=document.querySelector('.menu-color-item[data-state=checked]'),i=c.querySelector('[data-slot=menu-item-indicator]'),t=document.querySelector('.database-tree__title[data-kind=table]');return {check:getComputedStyle(i).color,color:t.dataset.tableColor,swatch:!!t.querySelector('.menu-color-swatch')};})()`);
  assert.equal(palette.check,'rgb(0, 0, 0)');assert.equal(palette.color,'cyan');assert.equal(palette.swatch,false);await key('Escape',27);await key('Escape',27);pass('36px tree rows; table deletion last; cyan background preference replaces the suffix tag and uses black menu Check');
  // Open through the production context menu and stream isolated browse results.
  await point(`document.querySelector('.database-tree__title[data-kind=table]')`,'right');await textButton('[role=menuitem]','查看表内容');await wait(`!!document.querySelector('.database-table-data .database-results__cell')`);
  const spacing=[];for(const width of [1280,960]){await command('Emulation.setDeviceMetricsOverride',{width,height:720,deviceScaleFactor:1,mobile:false});await delay(100);const gaps=await tableGaps();assert.ok(gaps.every(gap=>Math.abs(gap-8)<0.01),JSON.stringify(gaps));spacing.push({width,gaps});}
  await command('Emulation.setDeviceMetricsOverride',{width:1280,height:720,deviceScaleFactor:1,mobile:false});await assertLastDivider('.database-table-data table');pass('Table content has four equal 8px gaps at 1280px and 960px; last row keeps its separator');
  await click('.database-table-data input[aria-label="选择第 1 行"]');await wait(`document.querySelector('.database-table-data__selection').textContent.includes('已选 1 行')`);
  const actions=await evaluate(`(()=>{const a=document.querySelector('[aria-label=新增行]'),b=document.querySelector('[aria-label=删除选中行]');return {a:[a.offsetWidth,a.offsetHeight,getComputedStyle(a).backgroundColor],b:[b.offsetWidth,b.offsetHeight,getComputedStyle(b).backgroundColor],minus:b.querySelector('svg').classList.contains('lucide-minus')};})()`);assert.deepEqual(actions.a,actions.b);assert.ok(actions.minus);pass('Table row selection appears bottom-left; plus/minus actions share size and color');
  await click('[aria-label="搜索表数据"]');await fill('[aria-label="搜索当前已加载页"]','Bob');await wait(`document.querySelectorAll('.database-table-data tbody tr:not([aria-hidden])').length===1`);assert.ok(await evaluate(`document.querySelector('.database-table-data__selection').textContent.includes('当前已加载页：1 / 3 行')`));
  await click('[aria-label="选择当前筛选全部数据行"]');await wait(`document.querySelector('.database-table-data__selection').textContent.includes('已选 2 行')`);await click('[aria-label="清空表数据搜索"]');await wait(`document.querySelectorAll('.database-table-data tbody input[type=checkbox]:checked').length===2`);pass('Current-page search filters actual rows; select-all preserves hidden checked rows; clearing restores all rows');
  await command('Emulation.setDeviceMetricsOverride',{width:960,height:720,deviceScaleFactor:1,mobile:false});await delay(100);assert.ok((await tableGaps()).every(gap=>Math.abs(gap-8)<0.01));await screenshot('table-narrow-search');await command('Emulation.setDeviceMetricsOverride',{width:1280,height:720,deviceScaleFactor:1,mobile:false});pass('Expanded table search keeps equal spacing at the minimum desktop width');
  await fill('[aria-label="搜索当前已加载页"]','no-match');await wait(`document.querySelector('.database-table-data').textContent.includes('没有匹配的数据')`);await key('Escape',27);await screenshot('table-data');pass('Search has explicit loaded-page empty state and Escape closes it');
  const scrollbars=await evaluate(`(()=>{const e=document.querySelector('.database-table-data .database-results__scroll');return {width:getComputedStyle(e,'::-webkit-scrollbar').width,height:getComputedStyle(e,'::-webkit-scrollbar').height,corner:getComputedStyle(e,'::-webkit-scrollbar-corner').backgroundColor,button:getComputedStyle(e,'::-webkit-scrollbar-button').display,gap:getComputedStyle(e,'::-webkit-scrollbar-thumb').borderLeftWidth,clip:getComputedStyle(e,'::-webkit-scrollbar-thumb').backgroundClip};})()`);
  assert.equal(scrollbars.width,'10px');assert.equal(scrollbars.height,'10px');assert.equal(scrollbars.corner,'rgba(0, 0, 0, 0)');assert.equal(scrollbars.button,'none');assert.equal(scrollbars.gap,'2px');assert.equal(scrollbars.clip,'padding-box');pass('Both scrollbar directions use 10px tracks, 2px thumb gap, transparent corner and no arrow buttons');
  await click('.database-table-data [aria-label="新建查询"]');await wait(`!!document.querySelector('.text-code-editor--document .cm-editor')`,60000);
  assert.equal(await evaluate(`document.querySelector('.text-code-editor').classList.contains('text-code-editor--document')`),true);
  assert.ok(await evaluate(`[...document.querySelectorAll('.database-query-toolbar .button,.database-query-toolbar [data-slot=select-trigger]')].every(e=>e.getBoundingClientRect().height===32)`));
  await click('[aria-label="搜索 SQL"]');await wait(`!!document.querySelector('.cm-search')`);await screenshot('query-editor');pass('New query opens document editor with right-hand tools, CodeMirror search and 32px toolbar');
  await click('.database-query-tabs__item.is-active .terminal-tab__close');await wait(`!!document.querySelector('.database-table-data')`);
  await point(`document.querySelector('.database-tree__title[data-kind=table]')`,'right');await textButton('[role=menuitem]','设计表');await wait(`!!document.querySelector('.database-table-designer__column-row')`);
  await click('.database-table-designer__column-row');await wait(`!!document.querySelector('[aria-label="删除字段"]')`);
  const advanced=await evaluate(`(()=>{const a=document.querySelector('.database-table-designer__default-value'),b=a.querySelector('[data-slot=select-trigger]');return {display:getComputedStyle(a).display,center:Math.abs(a.getBoundingClientRect().y+a.getBoundingClientRect().height/2-b.getBoundingClientRect().y-b.getBoundingClientRect().height/2)};})()`);assert.equal(advanced.display,'flex');assert.ok(advanced.center<1);pass('Selecting a field reveals minus delete action and horizontally aligned default selector');
  for(const [theme,system] of [['light','light'],['dark','dark'],['system','light'],['system','dark']]){await command('Emulation.setEmulatedMedia',{features:[{name:'prefers-color-scheme',value:system}]});await evaluate(`window.fixtureTheme(${JSON.stringify(theme)})`);await assertNeutralPair('[aria-label="新增字段"]','[aria-label="删除字段"]');pass(`${theme}/${system}: field add/remove match in default, hover, active, focus and disabled states`);}
  await assertLastDivider('.database-table-designer__table');await click('[aria-label="新增字段"]');const fieldCount=await evaluate(`document.querySelectorAll('.database-table-designer__column-row').length`);await click('[aria-label="删除字段"]');assert.equal(await evaluate(`document.querySelectorAll('.database-table-designer__column-row').length`),fieldCount-1);assert.equal(await evaluate(`!!document.querySelector('.database-table-designer__toolbar [aria-label="删除字段"]')`),false);pass('Field minus removes the selected draft row and hides until another row is selected');
  await textButton('.database-table-designer__navigation [role=tab]','基本设置');await wait(`!!document.querySelector('.database-table-designer__general-form')`);assert.equal(await evaluate(`getComputedStyle(document.querySelector('.database-table-designer__general-form')).gridTemplateColumns.split(' ').length`),1);
  for(const label of ['索引','外键']){await textButton('.database-table-designer__navigation [role=tab]',label);assert.ok(await evaluate(`[...document.querySelectorAll('.database-table-designer__category[data-state=active] th')].every(e=>!e.textContent.includes('逗号分隔'))`));}pass('General settings are vertical; index and foreign key headings omit comma instruction');
  for(const [tab,add,remove] of [['索引','新增索引','删除索引'],['外键','新增外键','删除外键']]){
    await textButton('.database-table-designer__navigation [role=tab]',tab);assert.equal(await evaluate(`!!document.querySelector('.database-table-designer__toolbar [aria-label="${remove}"]')`),false);
    const row='.database-table-designer__category[data-state=active] tbody tr';await click(row);await wait(`!!document.querySelector('.database-table-designer__toolbar [aria-label="${remove}"]')`);
    await evaluate(`document.querySelectorAll('${row}')[1].focus()`);assert.equal(await evaluate(`document.querySelectorAll('${row}')[1].getAttribute('aria-selected')`),'true');
    for(const [theme,system] of [['light','light'],['dark','dark'],['system','light'],['system','dark']]){await command('Emulation.setEmulatedMedia',{features:[{name:'prefers-color-scheme',value:system}]});await evaluate(`window.fixtureTheme(${JSON.stringify(theme)})`);await assertNeutralPair('[aria-label="'+add+'"]','.database-table-designer__toolbar [aria-label="'+remove+'"]');}
    await assertLastDivider('.database-table-designer__category[data-state=active] table');await screenshot('designer-'+tab);await click('.database-table-designer__toolbar [aria-label="'+remove+'"]');assert.equal(await evaluate(`document.querySelectorAll('${row}').length`),1);assert.equal(await evaluate(`!!document.querySelector('.database-table-designer__toolbar [aria-label="${remove}"]')`),false);
    await click(row);await click('.database-table-designer__toolbar [aria-label="'+remove+'"]');await wait(`!!document.querySelector('.database-table-designer__empty')`);assert.equal(await evaluate(`!!document.querySelector('.database-table-designer__toolbar [aria-label="${remove}"]')`),false);await click('[aria-label="'+add+'"]');await wait(`!!document.querySelector('.database-table-designer__toolbar [aria-label="${remove}"]')`);pass(tab+': selection and keyboard focus reveal a neutral minus; correct rows removed; empty and re-add states work across four themes');
  }
  await textButton('.database-table-designer__navigation [role=tab]','字段');await click('[aria-label="新增字段"]');await click('[aria-label="SQL 预览"]');await wait(`!!document.querySelector('.database-sql-preview-dialog pre')`);const sql=await evaluate(`document.querySelector('.database-sql-preview-dialog code').textContent`);await textButton('.database-sql-preview-dialog button','复制');await wait(`window.fixture.clipboard===${JSON.stringify(sql)}`);await screenshot('sql-preview');await textButton('.database-sql-preview-dialog button','关闭');pass('SQL preview copies the complete multi-statement SQL');
  // CLI instances remain mounted across tab switches and release when closed.
  await click('.database-navigation__menu');await wait(`window.fixture.starts.length===1&&!!document.querySelector('[aria-label="搜索终端输出"]')`,60000);
  const termId=await evaluate(`window.fixture.starts[0].sessionId`);await click('[aria-label="搜索终端输出"]');await fill('[aria-label="搜索终端输出"]','not-present');await click('[aria-label="下一个终端匹配"]');await wait(`document.querySelector('.database-terminal-tools__search [role=status]').textContent.includes('没有匹配')`);await fill('[aria-label="搜索终端输出"]','fixture');await click('[aria-label="下一个终端匹配"]');await wait(`document.querySelector('.database-terminal-tools__search [role=status]').textContent===''`);await click('[aria-label="数据库命令历史"]');await textButton('.database-terminal-history button','上一条');await wait(`window.fixture.writes.some(text=>text.includes('\\u001b[A'))`);await key('Escape',27);
  await screenshot('terminal-tab');pass('CLI opens in a full workspace Tab with working floating output search and native-history controls');
  await activateDatabaseTab('people');assert.equal(await evaluate(`window.fixture.closes.length`),0);await activateDatabaseTab('UI MySQL · 命令行');assert.equal(await evaluate(`window.fixture.starts.length`),1);await click('.database-query-tabs__item.is-active .terminal-tab__close');await wait(`window.fixture.closes.includes(${JSON.stringify(termId)})`);pass('Switching CLI Tabs retains the session; closing releases its owned terminal');
  await evaluate('window.fixtureUnmount()');await command('Page.navigate',{url:url+'?reference=1'});await wait(`!!document.querySelector('.cloud-documents-home__data-row')`,60000);
  const reference=await evaluate(`(()=>{const e=document.querySelector('.cloud-documents__sidebar');const row=document.querySelector('.cloud-documents-home__data-row');return {sidebar:e.getBoundingClientRect().width,padding:getComputedStyle(e).padding,row:row.getBoundingClientRect().height,cellPadding:getComputedStyle(row.querySelector('td')).padding,toolbarHeight:document.querySelector('.cloud-documents-home__action').getBoundingClientRect().height};})()`);assert.equal(reference.sidebar,baseline.sidebar);assert.equal(reference.row,baseline.row);assert.equal(reference.cellPadding,baseline.cellPadding);assert.equal(reference.toolbarHeight,baseline.toolbarHeight);await screenshot('cloud-reference');pass('Rendered cloud reference confirms identical sidebar width, table row height, cell padding and toolbar height');
  reference.controls={};for(const [theme,system] of [['light','light'],['dark','dark'],['system','light'],['system','dark']]){await command('Emulation.setEmulatedMedia',{features:[{name:'prefers-color-scheme',value:system}]});await evaluate(`window.fixtureTheme(${JSON.stringify(theme)})`);for(const density of ['comfortable','compact']){await evaluate(`document.documentElement.dataset.density=${JSON.stringify(density)}`);const dimensions=await sidebarDimensions('.cloud-documents__search','.cloud-documents__home-link'),key=theme+'/'+system+'/'+density;reference.controls[key]=dimensions;assert.deepEqual(dimensions,baseline.controls[key]);}pass(`${theme}/${system}: cloud/database sidebar search and menu geometry identical in comfortable and compact density`);}
  await evaluate(`document.documentElement.dataset.density='comfortable'`);await assertLastDivider('.cloud-documents-home__table table');pass('Cloud document table retains the last-row separator');
  reference.clear=await sidebarClearDimensions('.cloud-documents__search');assert.deepEqual(reference.clear,baseline.clear);pass('Cloud and database filled-search clear actions have identical geometry and both clear the input');
  assert.deepEqual(runtimeErrors,[]);
  await writeFile(join(folder,'results.json'),JSON.stringify({passed:checks.length,failed:0,checks,baseline,reference,spacing,captureErrors,webPort,debugPort,environment:'Windows Edge headless; production React components; isolated IPC fixtures, no real databases'},null,2));
  console.log(JSON.stringify({passed:checks.length,failed:0,folder}));

  }
}catch(error){if(ws?.readyState===WebSocket.OPEN){await writeFile(join(folder,'failure-state.json'),JSON.stringify(await evaluate(`({fixtureSql:window.fixture?.sql,tabs:[...document.querySelectorAll('.terminal-tab__select')].map(e=>({title:e.title,text:e.textContent,width:e.getBoundingClientRect().width})),dialogs:[...document.querySelectorAll('[role=dialog],[role=alertdialog]')].map(e=>({role:e.getAttribute('role'),text:e.textContent})),active:document.activeElement?.outerHTML?.slice(0,2000)})`).catch(()=>null),null,2));await screenshot('failure').catch(()=>{});}await writeFile(join(folder,'failure.json'),JSON.stringify({passed:checks.length,checks,error:String(error),runtimeErrors},null,2));console.error('Evidence: '+folder);throw error;
}finally{
  // Close only this probe's Edge profile and Vite server, then verify their ports.
  if(ws?.readyState===WebSocket.OPEN){await evaluate('window.fixtureUnmount?.()').catch(()=>{});await command('Browser.close').catch(()=>{});ws.close();}
  for(const task of pending.values()){clearTimeout(task.timer);task.reject(Error('Probe closed'));}pending.clear();
  if(browser&&browser.exitCode===null){await Promise.race([new Promise(resolve=>browser.once('exit',resolve)),delay(5000)]);if(browser.exitCode===null){const killer=spawn('taskkill',['/PID',String(browser.pid),'/T','/F'],{stdio:'ignore',windowsHide:true});await new Promise(resolve=>killer.once('exit',resolve));}}
  await server.close();
  for(const port of [webPort,debugPort].filter(Boolean)){let closed=false;for(let i=0;i<50&&!closed;i++){try{await fetch(`http://127.0.0.1:${port}`,{signal:AbortSignal.timeout(200)});await delay(50);}catch{closed=true;}}assert.ok(closed,'Owned port released: '+port);}
  console.log('Owned browser, Vite server and ports released.');
}
