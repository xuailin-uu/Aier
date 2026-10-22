// Optional native WebView2 acceptance fixture. Requires an isolated application identifier,
// disposable MySQL on 23318 (P2) or 23320 (P3), and a task-owned CDP endpoint; never part of pnpm check.
import { writeFileSync } from 'node:fs';
import { setTimeout as sleep } from 'node:timers/promises';
const mode = process.argv[2] ?? 'flows';
const phase=process.env.DATABASE_ACCEPTANCE_PHASE??(mode==='transactions'?'3':'2');
if(!['2','3'].includes(phase))throw Error('unknown acceptance phase');
const fixturePort=phase==='3'?23320:23318,webPort=phase==='3'?1434:1433,fixtureUser=phase==='3'?'toolbox_writer':'toolbox_reader',fixturePrefix=`P${phase} `;
const checks = [];
let stage = 'connect', ws;
const pending = new Map();
let sequence = 0;
async function waitFor(fn, name, timeout=15000) {
  const end = Date.now()+timeout;
  while (Date.now()<end) { const value=await fn(); if(value) return value; await sleep(100); }
  throw Error(`timeout: ${name}`);
}
try {
  if(!['inspect','flows','themes','visibility','transactions','budget','release'].includes(mode))throw Error('unknown mode');
  const target=await waitFor(async()=>{
    try{return (await(await fetch(`http://127.0.0.1:${process.env.P2_CDP_PORT??(phase==='3'?'19876':'19875')}/json/list`,{signal:AbortSignal.timeout(2000)})).json()).find(p=>p.url?.startsWith(`http://127.0.0.1:${webPort}`));}catch{return null;}
  },'owned native webview',30000);
  ws=new WebSocket(target.webSocketDebuggerUrl);
  await new Promise((resolve,reject)=>{ws.addEventListener('open',resolve,{once:true});ws.addEventListener('error',reject,{once:true});});
  ws.addEventListener('message',event=>{const value=JSON.parse(event.data),item=pending.get(value.id);if(item){pending.delete(value.id);clearTimeout(item.timer);value.error?item.reject(Error(value.error.message)):item.resolve(value.result);}});
  function send(method,params={}){return new Promise((resolve,reject)=>{if(pending.size>=8){reject(Error('CDP request budget'));return;}const id=++sequence;const timer=setTimeout(()=>{pending.delete(id);reject(Error('CDP timeout '+method));},30000);pending.set(id,{resolve,reject,timer});ws.send(JSON.stringify({id,method,params}));});}
  async function evaluate(expression){const result=await send('Runtime.evaluate',{expression,awaitPromise:true,returnByValue:true,replMode:true});if(result.exceptionDetails)throw Error(result.exceptionDetails.exception?.description??result.exceptionDetails.text);return result.result?.value;}
  async function check(name,expression){if(!await evaluate(expression))throw Error('assertion failed: '+name);checks.push({name,passed:true});}
  async function clickSelector(selector){const point=await evaluate(`(()=>{const e=document.querySelector(${JSON.stringify(selector)});if(!e)throw Error('click target missing');e.scrollIntoView({block:'nearest'});const r=e.getBoundingClientRect();return {x:r.left+r.width/2,y:r.top+r.height/2};})()`);await send('Input.dispatchMouseEvent',{type:'mousePressed',button:'left',clickCount:1,...point});await send('Input.dispatchMouseEvent',{type:'mouseReleased',button:'left',clickCount:1,...point});}
  async function clickText(text){const selector=await evaluate(`(()=>{const e=[...document.querySelectorAll('button,[role=option],[role=menuitem]')].find(e=>e.getClientRects().length&&e.textContent.trim()===${JSON.stringify(text)});if(!e)throw Error('text target missing');e.setAttribute('data-p2-click','yes');return '[data-p2-click="yes"]';})()`);await clickSelector(selector);await evaluate(`document.querySelector('[data-p2-click]')?.removeAttribute('data-p2-click')`);}
  async function setSql(sql){await evaluate(`document.querySelector('.cm-content').focus()`);await send('Input.dispatchKeyEvent',{type:'keyDown',key:'a',code:'KeyA',modifiers:2,windowsVirtualKeyCode:65});await send('Input.dispatchKeyEvent',{type:'keyUp',key:'a',code:'KeyA',modifiers:2,windowsVirtualKeyCode:65});await send('Input.insertText',{text:sql});await waitFor(()=>evaluate(`document.querySelector('.cm-content').textContent===${JSON.stringify(sql)}`),'SQL editor input');}
  async function execute(sql,expected='已完成',shortcut=false){await setSql(sql);await evaluate(`window.__p2.beforeMessage=document.querySelector('.database-results__message')?.textContent`);if(shortcut){await send('Input.dispatchKeyEvent',{type:'keyDown',key:'Enter',code:'Enter',modifiers:2,windowsVirtualKeyCode:13});await send('Input.dispatchKeyEvent',{type:'keyUp',key:'Enter',code:'Enter',modifiers:2,windowsVirtualKeyCode:13});}else await evaluate(`__p2.click('运行')`);await waitFor(()=>evaluate(`document.querySelector('.database-results__message')?.textContent.includes(${JSON.stringify(expected)}) && ![...document.querySelectorAll('.database-query-tabs__list [role=tab]')].some(e=>e.dataset.state==='active'&&e.textContent.includes('执行中'))`),'query terminal '+expected,35000);}
  await send('Runtime.enable');await send('DOM.enable');await send('CSS.enable');await send('Page.enable');
  if(mode==='flows'||mode==='transactions'){await waitFor(()=>evaluate(`!!document.querySelector('.app-shell')`),'initial native UI',30000);await send('Page.reload');await waitFor(async()=>{try{return await evaluate(`!!document.querySelector('.app-shell')`);}catch{return false;}},'reload native UI',30000);}
  await evaluate(`window.__p2={visible:e=>!!(e&&e.getClientRects().length),click(text,root=document){const e=[...root.querySelectorAll('button,a')].find(e=>this.visible(e)&&e.textContent.trim()===text);if(!e)throw Error('button missing '+text);e.scrollIntoView({block:'nearest'});e.click();},async api(){return(await import('/src/lib/ipc/bindings.ts')).commands;},data(r){if(r.status!=='ok')throw Error(r.error.code);return r.data;},async profiles(){return this.data(await(await this.api()).listDatabaseConnections());},message(){return document.querySelector('.database-results__message')?.textContent??'';},trigger(text){const e=[...document.querySelectorAll('.database-objects__trigger')].find(e=>e.textContent.trim()===text&&this.visible(e));if(!e)throw Error('tree trigger missing '+text);e.scrollIntoView({block:'nearest'});e.click();return e.parentElement.parentElement;}}`);
  await waitFor(()=>evaluate(`!!document.querySelector('.app-shell')`),'React shell',30000);
  await check('isolated profile guard',`(await __p2.profiles()).every(p=>p.config.host==='127.0.0.1'&&p.config.port===${fixturePort}&&p.config.username==='${fixtureUser}'&&p.config.name.startsWith('${fixturePrefix}'))`);
  if(mode==='inspect'){console.log(JSON.stringify({profiles:await evaluate(`(await __p2.profiles()).map(p=>({name:p.config.name,state:p.state}))`),body:await evaluate(`document.body.innerText.slice(-2400)`),result:await evaluate(`({message:__p2.message(),layout:(()=>{let e=document.querySelector('.database-results__scroll');const out=[];while(e&&out.length<14){const r=e.getBoundingClientRect(),s=getComputedStyle(e);out.push({class:e.className,height:r.height,display:s.display,overflow:s.overflow,min:s.minHeight,flex:s.flex});e=e.parentElement;}return out;})(),domRows:document.querySelectorAll('.database-results tbody tr').length,tabs:[...document.querySelectorAll('.database-results__list [role=tab]')].map(e=>({text:e.textContent,state:e.dataset.state}))})`)}));}
  if(mode==='flows'){
    stage='seed isolated profile';
    await evaluate(`{const api=await __p2.api();let original=(await __p2.profiles()).find(p=>p.config.name==='${fixturePrefix}GUI');if(!original)original=__p2.data(await api.saveDatabaseConnection({id:null,config:{schemaVersion:1,name:'${fixturePrefix}GUI',engine:'mySql',host:'127.0.0.1',port:23318,username:'toolbox_reader',note:'P2 isolated native acceptance',connectTimeoutSeconds:5,autoConnect:false,visibleDatabases:['toolbox_p2']},password:{type:'clear'}}));__p2.data(await api.closeDatabaseConnection(original.id));__p2.data(await api.connectDatabase(original.id));__p2.originalId=original.id;__p2.click('数据库');}`);
    await waitFor(()=>evaluate(`!!document.querySelector('.database-page__connection')`),'connection route');
    await evaluate(`[...document.querySelectorAll('.database-page__connection')].find(e=>e.textContent.includes('${fixturePrefix}GUI')).click()`);
    await waitFor(()=>evaluate(`[...document.querySelectorAll('.database-objects__trigger')].some(e=>e.textContent.trim()==='toolbox_p2')`),'database tree data');
    await evaluate(`document.querySelector('[aria-label="刷新对象树"]').click()`);await sleep(100);await evaluate(`void __p2.trigger('toolbox_p2')`);
    await waitFor(()=>evaluate(`document.querySelector('.database-objects')?.textContent.includes('child')`),'lazy tables');
    await evaluate(`__p2.click('加载后 200 项',document.querySelector('.database-objects'))`);
    await waitFor(()=>evaluate(`![...document.querySelectorAll('.database-objects button')].some(e=>e.textContent==='加载后 200 项')`),'second metadata page loaded');await evaluate(`document.querySelector('.database-objects__tables').scrollTop=100000`);await waitFor(()=>evaluate(`document.querySelector('.database-objects')?.textContent.includes('value_types')`),'last virtual table');
    checks.push({name:'lazy database tree and second 200-object page',passed:true});
    await evaluate(`void(__p2.valueBranch=__p2.trigger('value_types'))`);await waitFor(()=>evaluate(`__p2.valueBranch.textContent.includes('字段')`),'table expanded');await evaluate(`__p2.click('字段',__p2.valueBranch)`);
    await waitFor(()=>evaluate(`__p2.valueBranch.textContent.includes('exact_value')`),'columns');
    await evaluate(`__p2.click('索引',__p2.valueBranch)`);
    await waitFor(()=>evaluate(`__p2.valueBranch.textContent.includes('PRIMARY')`),'indexes');
    await evaluate(`document.querySelector('.database-objects__tables').scrollTop=0`);await waitFor(()=>evaluate(`!![...document.querySelectorAll('.database-objects__trigger')].find(e=>e.textContent.trim()==='child')`),'first virtual table');await evaluate(`void(__p2.childBranch=__p2.trigger('child'))`);await waitFor(()=>evaluate(`__p2.childBranch.textContent.includes('外键')`),'child expanded');await evaluate(`__p2.click('外键',__p2.childBranch)`);
    await waitFor(()=>evaluate(`__p2.childBranch.textContent.includes('child_parent_fk')`),'foreign keys');
    checks.push({name:'real columns indexes and foreign keys',passed:true});
    stage='table browse';
    await evaluate(`document.querySelector('.database-objects__tables').scrollTop=100000`);await waitFor(()=>evaluate(`!!document.querySelector('[aria-label="浏览表 toolbox_p2.value_types"]')`),'virtual browse action');await evaluate(`document.querySelector('[aria-label="浏览表 toolbox_p2.value_types"]').click()`);
    await waitFor(()=>evaluate(`!!document.querySelector('.cm-content')`),'SQL editor');
    await evaluate(`__p2.click('运行')`);
    await waitFor(()=>evaluate(`__p2.message().includes('已完成')`),'table browse query');
    await check('table results preserve unsigned 64-bit integer',`[...document.querySelectorAll('.database-results__cell')].some(e=>e.textContent==='18446744073709551615')`);
    await evaluate(`document.querySelector('.database-results__cell').click()`);
    await check('value preview is exact and read only',`document.querySelector('.database-value-dialog textarea')?.value==='18446744073709551615'&&document.querySelector('.database-value-dialog textarea').readOnly`);
    await evaluate(`__p2.click('关闭',document.querySelector('.database-value-dialog'))`);
    stage='multi-results';
    await execute("SELECT 18446744073709551615 AS exact_integer; SELECT 1 AS empty_column WHERE FALSE; SELECT 'a;b' AS quoted",'已完成',true);
    await check('Ctrl Enter and three result sets',`document.querySelectorAll('.database-results__list [role=tab]').length===3`);
    await clickText('结果 2 · 0 行');await waitFor(()=>evaluate(`document.querySelector('.database-results thead')?.textContent.includes('empty_column')`),'empty result tab');
    await check('empty result retains columns',`document.querySelector('.database-results thead')?.textContent.includes('empty_column')&&document.querySelector('.database-results tbody')?.textContent.includes('没有结果行')`);
    await check('one global status bar contains live editor metrics',`document.querySelectorAll('.bottom-status-bar').length===1&&document.getElementById('bottom-status-bar-right-slot').textContent.includes('UTF-8')&&document.getElementById('bottom-status-bar-left-slot').textContent.includes('已完成')`);
    stage='optional database';
    await clickSelector('[aria-label="查询数据库"]');await waitFor(()=>evaluate(`!!document.querySelector('[role=option]')`),'database options');await clickText('不选择数据库');await sleep(100);
    await execute('SELECT DATABASE() AS current_database');
    await clickText('结果 1 · 1 行');await sleep(100);
    await check('no selected database supports expression queries',`document.querySelector('.database-results__cell')?.textContent==='NULL'`);
    stage='stop';
    await setSql('SELECT SLEEP(20)');await evaluate(`__p2.click('运行')`);
    await waitFor(()=>evaluate(`__p2.message().includes('正在执行')`),'running query');
    await evaluate(`__p2.click('停止')`);
    await waitFor(()=>evaluate(`!document.querySelector('.database-query-tabs__list [role=tab][data-state=active]').textContent.includes('执行中')&&__p2.message().includes('已停止')`),'stop release');
    checks.push({name:'stop waits for backend terminal and permits reuse',passed:true});
    await execute('SELECT 1 AS resumed');
    stage='bounded results';
    await execute('SELECT n FROM toolbox_p2.numbers','结果已达到');
    await check('10000-row cap and virtualized DOM',`document.querySelectorAll('.database-results tbody tr').length<80&&document.querySelector('.database-results__list').textContent.includes('10000 行')&&__p2.message().includes('结果已截断')`);
    await execute("SELECT REPEAT('x',2097153) AS oversized",'服务器响应超过接收预算');
    checks.push({name:'oversized packet closes session with visible truncation',passed:true});
    await execute('SELECT 1 AS after_oversize');
    stage='readonly reject';
    await execute('SELECT 1; COMMIT; DELETE FROM toolbox_p2.numbers','不支持该 SQL');
    checks.push({name:'transaction escape and writes rejected visibly',passed:true});
    await execute('SELECT 1 AS restored');
    stage='tab budget';
    for(let i=0;i<7;i++)await evaluate(`__p2.click('新建查询')`);
    await check('eight tabs and ninth disabled',`document.querySelectorAll('.database-query-tabs__list [role=tab]').length===8&&[...document.querySelectorAll('button')].find(e=>e.textContent.trim()==='新建查询').disabled`);
    for(let i=0;i<7;i++){await evaluate(`document.querySelector('.database-query-tabs__list > div:last-child > button.icon-button').click()`);await sleep(100);}
    await waitFor(()=>evaluate(`document.querySelectorAll('.database-query-tabs__list [role=tab]').length===1`),'tab close barriers');
    await execute('SELECT id, exact_value, missing_value, zero_date, binary_value FROM toolbox_p2.value_types');
    checks.push({name:'tab close releases sessions and retains remaining SQL',passed:true});
  }
  if(mode==='transactions'){
    if(phase!=='3')throw Error('transaction fixture requires P3');
    stage='transaction profile and SQL tab';
    await evaluate(`{const api=await __p2.api();let p=(await __p2.profiles()).find(p=>p.config.name==='P3 GUI');if(!p)p=__p2.data(await api.saveDatabaseConnection({id:null,config:{schemaVersion:1,name:'P3 GUI',engine:'mySql',host:'127.0.0.1',port:23320,username:'toolbox_writer',note:'P3 isolated native transaction acceptance',connectTimeoutSeconds:5,autoConnect:false,visibleDatabases:['toolbox_p3']},password:{type:'clear'}}));__p2.originalId=p.id;__p2.data(await api.closeDatabaseConnection(p.id));__p2.data(await api.connectDatabase(p.id));__p2.click('数据库');}`);
    await waitFor(()=>evaluate(`!!document.querySelector('.database-page__connection')`),'P3 connection route');
    await evaluate(`[...document.querySelectorAll('.database-page__connection')].find(e=>e.textContent.includes('${fixturePrefix}GUI')).click()`);
    await waitFor(()=>evaluate(`!!document.querySelector('[aria-label="在 toolbox_p3 新建查询"]')`),'P3 database tree');
    await evaluate(`document.querySelector('[aria-label="在 toolbox_p3 新建查询"]').click()`);
    await waitFor(()=>evaluate(`!!document.querySelector('.cm-content')`),'P3 editor');
    await evaluate(`__p2.scalar=async sql=>{const api=await __p2.api(),{Channel}=await import('/node_modules/.vite/deps/@tauri-apps_api_core.js');const s=__p2.data(await api.openDatabaseSession({connectionId:__p2.originalId,tabId:crypto.randomUUID(),database:'toolbox_p3'}));try{return await new Promise(async(resolve,reject)=>{let value;const timer=setTimeout(()=>reject(Error('observer deadline')),15000),c=new Channel();c.onmessage=f=>{if(f.payload.type==='rows')value=f.payload.rows[0]?.[0]?.value;if(f.payload.type==='terminal'){clearTimeout(timer);f.payload.error?reject(Error(f.payload.error.code)):resolve(value);}else void api.ackDatabaseQuery(f.taskId,f.sequence);};try{__p2.data(await api.startDatabaseQuery({sessionId:s.id,operationId:crypto.randomUUID(),sql,timeoutSeconds:10,allowImplicitCommit:false},c));}catch(e){clearTimeout(timer);reject(e);}});}finally{__p2.data(await api.closeDatabaseSession(s.id));}};`);
    async function modeManual(){await clickSelector('[aria-label="事务模式"]');await waitFor(()=>evaluate(`!!document.querySelector('[role=option]')`),'transaction modes');await clickText('手动事务');await waitFor(()=>evaluate(`document.querySelector('.database-transaction-toolbar [role=status]')?.textContent.includes('手动事务 · 无活动事务')`),'manual mode ready');}
    async function action(text,state){await evaluate(`__p2.click(${JSON.stringify(text)},document.querySelector('.database-transaction-toolbar'))`);await waitFor(()=>evaluate(`document.querySelector('.database-transaction-toolbar [role=status]')?.textContent.includes(${JSON.stringify(state)})&&!document.querySelector('.database-query-tabs__list [role=tab][data-state=active]').textContent.includes('执行中')`),'transaction '+text);}
    async function observe(id,expected){await check('server observer id '+id+' count '+expected,`(await __p2.scalar('SELECT COUNT(*) FROM transaction_values WHERE id=${id}'))==='${expected}'`);}
    await execute('DELETE FROM transaction_values WHERE id BETWEEN 9901 AND 9909');
    stage='manual rollback and commit';await modeManual();
    await execute('INSERT INTO transaction_values VALUES(9901,7)');await observe(9901,0);
    await check('active transaction disables target and mode changes',`document.querySelector('[aria-label="查询连接"]').disabled&&document.querySelector('[aria-label="查询数据库"]').disabled&&document.querySelector('[aria-label="事务模式"]').disabled&&document.getElementById('bottom-status-bar-left-slot').textContent.includes('事务进行中')`);
    await execute('SELECT value FROM transaction_values WHERE id=9901');await check('owned session sees uncommitted value',`document.querySelector('.database-results__cell').textContent==='7'`);
    await action('回滚','无活动事务');await observe(9901,0);
    await execute('INSERT INTO transaction_values VALUES(9901,8)');await action('提交','无活动事务');await observe(9901,1);
    stage='DDL confirmation and implicit commit';
    await execute('INSERT INTO transaction_values VALUES(9902,1)');
    await setSql('CREATE TABLE native_ddl_p3(id INT PRIMARY KEY) ENGINE=InnoDB');await evaluate(`__p2.click('运行')`);
    await waitFor(()=>evaluate(`document.querySelector('[role=alertdialog]')?.textContent.includes('确认执行 DDL')`),'DDL consent');await observe(9902,0);
    await evaluate(`__p2.click('取消',document.querySelector('[role=alertdialog]'))`);
    await check('cancel DDL keeps pending transaction',`document.querySelector('.database-transaction-toolbar [role=status]').textContent.includes('事务进行中')`);
    await evaluate(`__p2.click('运行')`);await waitFor(()=>evaluate(`!!document.querySelector('[role=alertdialog]')`),'DDL consent again');await evaluate(`__p2.click('确认执行',document.querySelector('[role=alertdialog]'))`);
    await waitFor(()=>evaluate(`__p2.message().includes('已完成')&&__p2.message().includes('DDL 可能已隐式提交')`),'actual DDL');await observe(9902,1);
    await check('server DDL ends the active transaction',`document.querySelector('.database-transaction-toolbar [role=status]').textContent.includes('无活动事务')`);
    await setSql('DROP TABLE native_ddl_p3');await evaluate(`__p2.click('运行')`);await waitFor(()=>evaluate(`!!document.querySelector('[role=alertdialog]')`),'DDL cleanup consent');await evaluate(`__p2.click('确认执行',document.querySelector('[role=alertdialog]'))`);await waitFor(()=>evaluate(`__p2.message().includes('已完成')`),'DDL cleanup');
    stage='close uncommitted tab';
    await execute('INSERT INTO transaction_values VALUES(9903,1)');
    await evaluate(`document.querySelector('.database-query-tabs__item > button.icon-button').click()`);await waitFor(()=>evaluate(`document.querySelector('[role=alertdialog]')?.textContent.includes('关闭查询会话')`),'transaction close consent');await evaluate(`__p2.click('取消',document.querySelector('[role=alertdialog]'))`);await check('cancel closing keeps tab and transaction',`document.querySelectorAll('.database-query-tabs__item').length===1&&document.querySelector('.database-transaction-toolbar [role=status]').textContent.includes('事务进行中')`);
    await evaluate(`document.querySelector('.database-query-tabs__item > button.icon-button').click()`);await waitFor(()=>evaluate(`!!document.querySelector('[role=alertdialog]')`),'close consent again');await evaluate(`__p2.click('关闭并回滚',document.querySelector('[role=alertdialog]'))`);await waitFor(()=>evaluate(`document.querySelectorAll('.database-query-tabs__item').length===0`),'closed transaction tab');await observe(9903,0);
    stage='cancel and manual session reconstruction';
    await evaluate(`document.querySelector('[aria-label="在 toolbox_p3 新建查询"]').click()`);await waitFor(()=>evaluate(`!!document.querySelector('.cm-content')`),'second SQL tab');await modeManual();await execute('INSERT INTO transaction_values VALUES(9904,1)');
    await setSql('SELECT SLEEP(20)');await evaluate(`__p2.click('运行')`);await waitFor(()=>evaluate(`__p2.message().includes('正在执行')`),'manual sleep');await evaluate(`__p2.click('停止')`);await waitFor(()=>evaluate(`__p2.message().includes('已停止')`),'cancel barrier');await observe(9904,0);
    await setSql('INSERT INTO transaction_values VALUES(9904,2)');await evaluate(`__p2.click('运行')`);await observe(9904,0);
    await check('ended manual session cannot silently autocommit new SQL',`document.querySelector('.database-transaction-toolbar [role=status]').textContent.includes('会话已关闭')`);
    await action('重建会话','手动事务 · 无活动事务');await execute('INSERT INTO transaction_values VALUES(9904,3)');await observe(9904,0);await action('回滚','无活动事务');
    stage='partial autocommit failure';
    await clickSelector('[aria-label="事务模式"]');await waitFor(()=>evaluate(`!!document.querySelector('[role=option]')`),'mode options');await clickText('自动提交');await waitFor(()=>evaluate(`document.querySelector('.database-transaction-toolbar [role=status]').textContent.includes('自动提交 · 无活动事务')`),'autocommit mode');
    await execute('INSERT INTO transaction_values VALUES(9905,1); INSERT INTO transaction_values VALUES(9905,2); INSERT INTO transaction_values VALUES(9906,1)','已完成 1 条');await observe(9905,1);await observe(9906,0);
    await check('failed session closes and partial commit risk is visible',`document.querySelector('.database-transaction-toolbar [role=status]').textContent.includes('会话已关闭')&&__p2.message().includes('已提交操作不会撤销')`);
    stage='busy global slots preserve pending transaction';
    await action('开始事务','事务进行中');await execute('INSERT INTO transaction_values VALUES(9909,1)');
    await evaluate(`{const api=await __p2.api(),original=(await __p2.profiles()).find(p=>p.config.name==='P3 GUI'),{Channel}=await import('/node_modules/.vite/deps/@tauri-apps_api_core.js');__p2.busy={ids:[],sessions:[],tasks:[]};for(let i=1;i<=2;i++){let p=(await __p2.profiles()).find(p=>p.config.name==='P3 budget '+i);if(!p)p=__p2.data(await api.saveDatabaseConnection({id:null,config:{...original.config,name:'P3 budget '+i,autoConnect:false},password:{type:'clear'}}));__p2.data(await api.connectDatabase(p.id));__p2.busy.ids.push(p.id);for(let j=0;j<3;j++){__p2.busy.sessions.push(__p2.data(await api.openDatabaseSession({connectionId:p.id,tabId:crypto.randomUUID(),database:'toolbox_p3'})));await new Promise(r=>setTimeout(r,150));}}for(const s of __p2.busy.sessions.slice(0,4)){const c=new Channel();c.onmessage=f=>{if(f.payload.type!=='terminal')void api.ackDatabaseQuery(f.taskId,f.sequence);};__p2.busy.tasks.push(__p2.data(await api.startDatabaseQuery({sessionId:s.id,operationId:crypto.randomUUID(),sql:'SELECT SLEEP(30)',timeoutSeconds:40,allowImplicitCommit:false},c)));}}`);
    await execute('SELECT 1 AS busy_attempt','数据库连接操作正在进行');
    await check('busy command keeps transaction and commit action',`document.querySelector('.database-transaction-toolbar [role=status]').textContent.includes('事务进行中')&&![...document.querySelectorAll('.database-transaction-toolbar button')].find(e=>e.textContent==='提交').disabled`);
    await evaluate(`{const api=await __p2.api();for(const id of __p2.busy.tasks)__p2.data(await api.cancelDatabaseQuery(id));for(const id of __p2.busy.ids)__p2.data(await api.closeDatabaseConnection(id));}`);
    await observe(9909,0);await action('提交','无活动事务');await observe(9909,1);
    checks.push({name:'busy rejection does not rollback an existing transaction',passed:true});
    await execute('SELECT id, value FROM transaction_values WHERE id BETWEEN 9901 AND 9906 ORDER BY id');
  }
  if(mode==='themes'){
    stage='theme and states';
    for(const theme of ['light','dark']){
      await evaluate(`(await import('/src/stores/ui-store.ts')).useUiStore.getState().setTheme('${theme}')`);
      await waitFor(()=>evaluate(`document.documentElement.dataset.theme==='${theme}'`),'theme');
      await check(theme+' editor and table visible',`(()=>{const e=document.querySelector('.cm-editor')?.getBoundingClientRect(),r=document.querySelector('.database-results__scroll')?.getBoundingClientRect();return e?.height>=90&&r?.height>=60&&e.right<=innerWidth&&r.right<=innerWidth;})()`);
      await evaluate(`document.querySelector('.database-page__sidebar').scrollTop=0;document.activeElement.blur()`);await sleep(200);
      const shot=await send('Page.captureScreenshot',{format:'png'});writeFileSync(`${process.env.TEMP}/tools-desktop-p${phase}-${theme}.png`,Buffer.from(shot.data,'base64'));
    }
    for(const theme of ['light','dark']){
      await evaluate(`(await import('/src/stores/ui-store.ts')).useUiStore.getState().setTheme('${theme}')`);
      await waitFor(()=>evaluate(`document.documentElement.dataset.theme==='${theme}'`),'state theme');
    for(const selector of ['.database-objects__trigger','.database-query-tabs__item > [role=tab]','.database-results__cell']){
      const {root}=await send('DOM.getDocument');const {nodeId}=await send('DOM.querySelector',{nodeId:root.nodeId,selector});if(!nodeId)throw Error('state target missing');
      for(const state of ['hover','active','focus-visible']){await send('CSS.forcePseudoState',{nodeId,forcedPseudoClasses:[state]});await check(theme+' '+selector+' '+state,`(()=>{const s=getComputedStyle(document.querySelector(${JSON.stringify(selector)}));return ${JSON.stringify(state)}==='focus-visible'?parseFloat(s.outlineWidth)>0:s.backgroundColor!=='rgba(0, 0, 0, 0)';})()`);}await send('CSS.forcePseudoState',{nodeId,forcedPseudoClasses:[]});
    }
    }
    if(phase==='3'){await evaluate(`{const api=await __p2.api(),p=(await __p2.profiles()).find(p=>p.config.name==='P3 GUI'),tabId=document.querySelector('.database-query-tabs__list [role=tab][data-state=active]').id.match(/[0-9a-f]{8}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{12}$/)?.[0];if(!tabId)throw Error('owned tab identity missing');const session=__p2.data(await api.openDatabaseSession({connectionId:p.id,tabId,database:'toolbox_p3'}));__p2.data(await api.closeDatabaseSession(session.id));}`);await waitFor(()=>evaluate(`[...document.querySelectorAll('.database-transaction-toolbar button')].some(e=>e.textContent==='重建会话')`),'expired session rebuild action');}
    await send('Emulation.setDeviceMetricsOverride',{width:960,height:640,deviceScaleFactor:1.5,mobile:false});
    await sleep(200);writeFileSync(`${process.env.TEMP}/tools-desktop-p${phase}-minimum-layout.json`,JSON.stringify(await evaluate(`({width:innerWidth,height:innerHeight,editor:document.querySelector('.cm-editor').getBoundingClientRect().toJSON(),results:document.querySelector('.database-results__scroll').getBoundingClientRect().toJSON(),panel:document.querySelector('.database-query-tabs__panel').getBoundingClientRect().toJSON(),toolbars:[...document.querySelectorAll('.database-query-tabs__panel>.database-page__toolbar')].map(e=>e.getBoundingClientRect().toJSON()),note:document.querySelector('.database-transaction-note')?.getBoundingClientRect().toJSON()})`)));
    await check('minimum viewport keeps SQL and results usable',`(()=>{const e=document.querySelector('.cm-editor').getBoundingClientRect(),r=document.querySelector('.database-results__scroll').getBoundingClientRect();return e.height>=90&&r.height>=60&&e.right<=innerWidth&&r.right<=innerWidth&&r.bottom<=innerHeight;})()`);
    await send('Emulation.clearDeviceMetricsOverride');
    await evaluate(`(await import('/src/stores/ui-store.ts')).useUiStore.getState().setTheme('system')`);
    for(const scheme of ['dark','light']){await send('Emulation.setEmulatedMedia',{features:[{name:'prefers-color-scheme',value:scheme}]});await waitFor(()=>evaluate(`document.documentElement.dataset.theme==='${scheme}'`),'System '+scheme);checks.push({name:'System follows '+scheme,passed:true});}
  }
  if(mode==='visibility'){
    stage='workspace visibility lifecycle';
    if(phase==='3'){await execute('DELETE FROM toolbox_p3.transaction_values WHERE id IN(9907,9908)');await clickSelector('[aria-label="事务模式"]');await waitFor(()=>evaluate(`!!document.querySelector('[role=option]')`),'manual visibility options');await clickText('手动事务');await waitFor(()=>evaluate(`document.querySelector('.database-transaction-toolbar [role=status]').textContent.includes('手动事务 · 无活动事务')`),'manual visibility mode');await execute('INSERT INTO toolbox_p3.transaction_values VALUES(9907,1)');}
    await setSql('SELECT SLEEP(20)');await evaluate(`__p2.click('运行')`);await waitFor(()=>evaluate(`__p2.message().includes('正在执行')`),'query before split');
    const point=await evaluate(`(()=>{const r=document.querySelector('.workspace-tab__select').getBoundingClientRect();return {x:r.left+r.width/2,y:r.top+r.height/2};})()`);await send('Input.dispatchMouseEvent',{type:'mousePressed',button:'right',clickCount:1,...point});await send('Input.dispatchMouseEvent',{type:'mouseReleased',button:'right',clickCount:1,...point});await waitFor(()=>evaluate(`!!document.querySelector('[role=menuitem]')`),'workspace context menu');await clickText('向右分屏');
    await waitFor(()=>evaluate(`!!document.querySelector('.workspace-cached-page--split .database-page .cm-editor')`),'visible secondary database pane');
    await check('visible split retains the live SQL editor',`!!document.querySelector('.workspace-cached-page--split .cm-editor')&&[...document.querySelectorAll('button')].some(e=>e.textContent.trim()==='停止'&&!e.disabled)`);
    await check('secondary pane does not overwrite primary footer',`document.getElementById('bottom-status-bar-right-slot').textContent.trim()===''`);
    await evaluate(`__p2.click('停止')`);await waitFor(()=>evaluate(`__p2.message().includes('已停止')`),'stop in split pane');
    if(phase==='3'){await evaluate(`__p2.click('重建会话')`);await waitFor(()=>evaluate(`document.querySelector('.database-transaction-toolbar [role=status]').textContent.includes('手动事务 · 无活动事务')`),'new manual split session');await execute('INSERT INTO toolbox_p3.transaction_values VALUES(9908,1)');}
    await setSql('SELECT SLEEP(20)');await evaluate(`__p2.click('运行')`);await waitFor(()=>evaluate(`__p2.message().includes('正在执行')`),'second split query');
    await evaluate(`(await import('/src/stores/workspace-tabs-store.ts')).useWorkspaceTabsStore.getState().closeSplit()`);
    await waitFor(()=>evaluate(`!document.querySelector('.database-page .cm-editor')&&!document.querySelector('.database-page .database-objects')`),'hidden page releases editor and object cache');
    checks.push({name:'hidden page closes query sessions and releases heavy views',passed:true});
    await sleep(1500);
    await evaluate(`__p2.click('数据库')`);
    await waitFor(()=>evaluate(`!!document.querySelector('.database-page .cm-content')`),'restore SQL draft');
    if(phase==='3'){await check('hidden manual transaction reports a closed session',`document.querySelector('.database-transaction-toolbar [role=status]').textContent.includes('手动事务 · 会话已关闭')`);await evaluate(`__p2.click('重建会话')`);await waitFor(()=>evaluate(`document.querySelector('.database-transaction-toolbar [role=status]').textContent.includes('手动事务 · 无活动事务')`),'rebuild after hiding');}
    await execute('SELECT 1 AS after_visibility');
    checks.push({name:'returning to page restores SQL draft and opens a fresh session',passed:true});
  }
  if(mode==='release'){
    stage='native release';await evaluate(`{const api=await __p2.api();for(const p of await __p2.profiles())__p2.data(await api.closeDatabaseConnection(p.id));}`);
    await check('all native connections disconnected',`(await __p2.profiles()).every(p=>p.state==='disconnected')`);
  }
  if(mode==='budget'){
    stage='native active-query shutdown load';
    await evaluate(`{const api=await __p2.api(),original=(await __p2.profiles()).find(p=>p.config.name==='${fixturePrefix}GUI');const {Channel}=await import('/node_modules/.vite/deps/@tauri-apps_api_core.js');__p2.budget={sessions:[],tasks:[],ids:[]};for(const p of await __p2.profiles())__p2.data(await api.closeDatabaseConnection(p.id));for(let i=0;i<3;i++){let p=original;if(i){p=(await __p2.profiles()).find(p=>p.config.name==='${fixturePrefix}budget '+i)??__p2.data(await api.saveDatabaseConnection({id:null,config:{...original.config,name:'${fixturePrefix}budget '+i,autoConnect:false},password:{type:'clear'}}));}__p2.data(await api.connectDatabase(p.id));__p2.budget.ids.push(p.id);}for(let i=0;i<8;i++){const s=__p2.data(await api.openDatabaseSession({connectionId:__p2.budget.ids[0],tabId:crypto.randomUUID(),database:null}));__p2.budget.sessions.push(s);await new Promise(r=>setTimeout(r,150));}const blocked=await api.openDatabaseSession({connectionId:__p2.budget.ids[0],tabId:crypto.randomUUID(),database:null});if(blocked.status!=='error'||blocked.error.code!=='database.limit_exceeded')throw Error('global session cap');if(${phase==='3'}){__p2.once=async invoke=>{const c=new Channel();let task;await new Promise(async(resolve,reject)=>{const timer=setTimeout(()=>reject(Error('transaction load deadline')),8000);c.onmessage=f=>{if(f.payload.type!=='terminal')void api.ackDatabaseQuery(f.taskId,f.sequence);else{task=f.taskId;clearTimeout(timer);f.payload.error?reject(Error(f.payload.error.code)):resolve();}};try{__p2.data(await invoke(c));}catch(e){clearTimeout(timer);reject(e);}});__p2.data(await api.cancelDatabaseQuery(task));};for(let i=0;i<4;i++){const sessionId=__p2.budget.sessions[i].id;await __p2.once(c=>api.controlDatabaseTransaction({sessionId,operationId:crypto.randomUUID(),action:'begin'},c));await __p2.once(c=>api.startDatabaseQuery({sessionId,operationId:crypto.randomUUID(),sql:'INSERT INTO toolbox_p3.transaction_values VALUES('+(9910+i)+',1)',timeoutSeconds:10,allowImplicitCommit:false},c));}}for(const s of __p2.budget.sessions.slice(0,4)){const c=new Channel();c.onmessage=f=>{if(f.payload.type!=='terminal')void api.ackDatabaseQuery(f.taskId,f.sequence);};__p2.budget.tasks.push(__p2.data(await api.startDatabaseQuery({sessionId:s.id,operationId:crypto.randomUUID(),sql:'SELECT SLEEP(120)',timeoutSeconds:180},c)));}const q=await api.startDatabaseQuery({sessionId:__p2.budget.sessions[4].id,operationId:crypto.randomUUID(),sql:'SELECT 1',timeoutSeconds:25},new Channel());if(q.status!=='error'||q.error.code!=='database.busy')throw Error('query cap');}`);
    checks.push({name:'eight same-connection sessions and ninth rejected',passed:true},{name:'four active queries and fifth rejected',passed:true});
  }
  const report={stage,checks};writeFileSync(`${process.env.TEMP}/tools-desktop-p${phase}-${mode}-checks.json`,JSON.stringify(report));if(mode!=='inspect')console.log(JSON.stringify(report));
}catch(error){console.error(JSON.stringify({stage,error:String(error.message).slice(0,1800),checks}));process.exitCode=1;}
finally{for(const item of pending.values())clearTimeout(item.timer);ws?.close();}
