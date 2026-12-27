// Invoked solely by the supervised D-drive run.mjs against a fresh isolated build.
import { createReadStream, existsSync, readFileSync, realpathSync, writeFileSync } from 'node:fs';
import { dirname, join } from 'node:path';
import { fileURLToPath } from 'node:url';
import { initialize, script, databaseSnapshot, verifyExport, readMarker, writeMarker, original, edited } from './b3-data.mjs';

const base = dirname(fileURLToPath(import.meta.url));
const title = 'B3 SQLite';
const legacy = ({r}) => /^base3[a-z0-9]*$/i.test(r.variant);
// Keep like-for-like manual-mode runs separate from the explicit BEGIN regression.
const explicitBegin = ({mode,r}) => mode==='transaction' &&
  ['begin','longbegin'].some(prefix=>r.label.startsWith(r.variant+'-transaction-'+prefix));
const samePath = (left,right) => left.toLowerCase() === right.toLowerCase();
const count = (r,name) => r.status.filter(item => item.line.trim() === 'MEASURE b3_' + name).length;

async function requireHarness(args, mode) {
  const {r} = args;
  if (process.platform !== 'win32' || args.permit !== '--private-desktop' || !args.fresh ||
      r.profile !== 'fresh' || args.mode !== mode || r.mode !== mode || r.loopback !== true ||
      !/^[a-zA-Z0-9-]+$/.test(r.label) || !/^[a-zA-Z0-9-]+$/.test(r.variant) ||
      !r.label.startsWith(r.variant+'-'+mode+'-') || !base.toLowerCase().startsWith('d:\\developertoolbox\\')) {
    throw Error('Requires fresh supervised Windows SQLite profile');
  }
  const folder = join(base,'isolated',r.label);
  const exe = join(base,r.variant,'residency-fixture.exe');
  for (const path of [base, folder, exe]) {
    if (!samePath(realpathSync.native(path),path)) throw Error('Fixture location is redirected');
  }
  // Refuse old builds before any system file dialog can open.
  const markers = ['sqlite','connect_database','open_database_session','start_database_query','close_database_connection',...(legacy(args)?[]:['resume_database_file_task']),
    ...(mode === 'database' ? ['script','start_database_script','cancel_database_file_task'] :
      ['export','start_database_export','control_database_transaction'])].map(key => Buffer.from('MEASURE b3_'+key));
  let carry = Buffer.alloc(0);
  for await (const block of createReadStream(exe,{highWaterMark:1024*1024})) {
    const merged = Buffer.concat([carry,block]);
    for (let i=markers.length-1;i>=0;i--) if (merged.includes(markers[i])) markers.splice(i,1);
    if (!markers.length) break;
    carry = merged.subarray(-100);
  }
  if (markers.length) throw Error('Missing supervised SQLite hooks: '+markers.map(item=>item.toString()).join(', '));
  const sqlite = join(folder,'b3.sqlite');
  const input = join(folder,'b3.sql');
  const output = join(folder,'b3-export.sql');
  if ([sqlite,input,output,sqlite+'-wal',sqlite+'-shm',sqlite+'-journal'].some(path=>existsSync(path))) {
    throw Error('Refusing to reuse a SQLite fixture or sidecar');
  }
  const {DatabaseSync} = await import('node:sqlite');
  writeFileSync(sqlite,'',{flag:'wx'});
  writeFileSync(input,script,{flag:'wx'});
  const db = new DatabaseSync(sqlite);
  try { initialize(db); databaseSnapshot(db); } finally { db.close(); }
  const snapshot = () => {
    const reader = new DatabaseSync(sqlite,{readOnly:true});
    try { return databaseSnapshot(reader); } finally { reader.close(); }
  };
  return {sqlite,output,snapshot,lock:() => new DatabaseSync(sqlite)};
}

// Browser functions run in the isolated renderer only. Use the application's
// generated bindings, its picker token and its real native connection registry.
async function installFixture(path,name,expectedId) {
  if (location.origin !== 'http://127.0.0.1:1439') throw Error('Unexpected database test surface');
  const file = performance.getEntriesByType('resource').find(entry => entry.name.includes('/assets/bindings-'));
  const module = file && await import(file.name);
  const commands = window.__b3?.commands ?? window.__gateCommands ?? (module && Object.values(module).find(v => v && typeof v === 'object' && typeof v.listDatabaseConnections === 'function'));
  if (!commands) throw Error('Missing database bindings');
  async function data(response) {
    const result = await response;
    if (result.status !== 'ok') throw Error(result.error.code);
    return result.data;
  }
  const matches = value => value?.replace(/^\\\\\?\\/,'').toLowerCase() === path.toLowerCase();
  const existing = await data(commands.listDatabaseConnections());
  if (expectedId === null) {
    if (existing.length || window.__b3 || document.querySelector('.database-page')) throw Error('Profile already has database state');
    const file = await data(commands.pickSqliteFile({createNew:false}));
    if (!file || file.fileName !== 'b3.sqlite' || !matches(file.filePath)) throw Error('Unrecognised SQLite selection');
    const saved = await data(commands.saveDatabaseConnection({
      id:null, password:{type:'clear'}, sshCredentials:null,
      config:{schemaVersion:1,name,engine:'sqlite',host:'',port:0,username:'',note:'',connectTimeoutSeconds:10,
        autoConnect:false,visibleDatabases:[],databaseFilterEnabled:false,tlsMode:'disabled',ssh:null,
        sqliteFileToken:file.token,sqliteFileName:file.fileName,sqliteReadOnly:false},
    }));
    if (saved.state !== 'disconnected') throw Error('Fixture unexpectedly connected during creation');
    expectedId = saved.id;
  }
  async function connection() {
    const list = await data(commands.listDatabaseConnections());
    const entry = list[0];
    if (list.length !== 1 || entry.id !== expectedId || entry.config.engine !== 'sqlite' ||
        !matches(entry.sqliteFilePath) || entry.config.autoConnect || entry.config.name !== name) {
      throw Error('Isolated database identity changed');
    }
    return entry.state;
  }
  await connection();
  if (!window.__b3) {
    const observation = window.__b3 = {commands,data,connection,id:expectedId,queries:0,session:null,changes:0,
      channelType:null,sql:null,unexpected:0,terminal:0,starts:0,task:null,wrongTask:0,resumes:0,cancels:0};
    const start = commands.startDatabaseQuery;
    commands.startDatabaseQuery = (request,channel) => {
      if (request.sql !== observation.sql) observation.unexpected++;
      observation.sql = null;
      if (observation.session && observation.session !== request.sessionId) observation.changes++;
      observation.session = request.sessionId;
      observation.queries++;
      observation.channelType = channel.constructor;
      const receive = channel.onmessage;
      channel.onmessage = frame => {
        if (frame.payload.type === 'terminal') {
          observation.terminal++;
          observation.outcome = frame.payload.outcome;
          observation.error = frame.payload.error?.code ?? null;
        }
        receive(frame);
      };
      return start(request,channel);
    };
    for (const key of ['startDatabaseScript','startDatabaseExport']) {
      const start = commands[key];
      commands[key] = async (...args) => {
        observation.starts++;
        const result = await start(...args);
        if (result.status === 'ok') observation.task = result.data;
        else observation.fileError = result.error.code;
        return result;
      };
    }
    for (const key of ['resumeDatabaseFileTask','cancelDatabaseFileTask']) {
      const execute = commands[key];
      if (typeof execute !== 'function') continue;
      commands[key] = (task,...args) => {
        if (task !== observation.task || !task) observation.wrongTask++;
        if (key === 'resumeDatabaseFileTask') observation.resumes++;
        else observation.cancels++;
        return execute(task,...args);
      };
    }
  }
  return expectedId;
}


function inspect() {
  const node = (kind,name) => [...document.querySelectorAll('.database-tree__title[data-kind="'+kind+'"]')].find(el =>
    !name || el.querySelector('span')?.textContent === name);
  const connection = node('connection','B3 SQLite');
  const db = node('database','b3.sqlite');
  const table = node('table','b3_record');
  const view = window.__b3;
  const raw = localStorage.getItem('toolbox:workspace-resume-v2') ?? '';
  return {
    page:!!document.querySelector('.database-page'), tree:!!table, connected:connection?.dataset.connected === 'true',
    disconnected:connection?.dataset.connected === 'false' && !db, selected:!!table?.closest('.ant-tree-node-selected,.ant-tree-treenode-selected,[aria-selected=true]'),
    handoff:!!(raw && JSON.parse(raw).handoff), safe:!['b3.sqlite','b3_record','b3.sql','SELECT marker','UPDATE b3_record'].some(value=>raw.includes(value)),
    renewed:!!window.__toolboxResumeGeneration, visibility:document.visibilityState, origin:performance.timeOrigin,
    resources:window.__toolboxResidency?.(), file:!!document.querySelector('.database-file-task-dialog'),
    fileState:document.querySelector('.database-file-task-dialog__progress strong')?.textContent ?? null,
    starts:view?.starts, cancels:view?.cancels, resumes:view?.resumes, wrongTask:view?.wrongTask, fileError:view?.fileError,
    editor:!!document.querySelector('.database-page .cm-content'), rollback:[...document.querySelectorAll('.database-query-toolbar button')].some(button=>button.textContent.trim()==='回滚' && !button.disabled),
    queries:view?.queries, terminal:view?.terminal, changes:view?.changes, unexpected:view?.unexpected, error:view?.error,
    outcome:view?.outcome, hasTask:!!view?.task,
  };
}
const markerNames = ['sqlite','connect_database','open_database_session','start_database_query','control_database_transaction',
  'script','export','start_database_script','start_database_export','resume_database_file_task','cancel_database_file_task','close_database_connection'];
async function check(args,tag,extra={}) {
  const value = await args.call(inspect);
  const native = Object.fromEntries(markerNames.map(name=>[name,count(args.r,name)]));
  args.r.checks.push({tag:'b3-'+tag,...value,native,...extra});
  if (!value.safe || value.wrongTask || value.changes || value.unexpected || value.fileError || value.error) {
    throw Error('Database operation identity, privacy or execution mismatch during '+tag);
  }
  return value;
}
async function markers(args, expected) {
  const mismatch = () => Object.entries(expected).find(([key,value])=>count(args.r,key)!==value);
  if (mismatch()) await args.delay(150);
  const difference = mismatch();
  if (difference) throw Error('Unexpected native '+difference[0]+' count '+count(args.r,difference[0])+'; expected '+difference[1]);
}

function treeEvent(kind,event,name) {
  const node = [...document.querySelectorAll('.database-tree__title[data-kind="'+kind+'"]')].find(el =>
    name ? el.querySelector('span')?.textContent === name : el.dataset.objectKind === 'tables');
  if (!node) return false;
  const box = node.getBoundingClientRect();
  if (!(box.width > 0 && box.height > 0)) return false;
  if (event === 'click') node.click();
  else node.dispatchEvent(new MouseEvent(event,{
    bubbles:true,cancelable:true,view:window,clientX:box.x+6,clientY:box.y+6,
    button:event === 'contextmenu' ? 2 : 0,detail:event === 'dblclick' ? 2 : 1,
  }));
  return true;
}
async function tree(args,kind,event,name) {
  await args.until(()=>args.call(treeEvent,kind,event,name),7000,'visible '+kind+' tree entry');
}
async function click(args,selector,text) {
  await args.until(()=>args.call((selector,text)=>{
    const target = [...document.querySelectorAll(selector)].find(el =>
      (!text || el.textContent.trim() === text) && !el.disabled &&
      !el.hasAttribute('data-disabled') && el.getAttribute('aria-disabled')!=='true' &&
      el.getBoundingClientRect().width > 0 && el.getBoundingClientRect().height > 0);
    if (!target) return false;
    target.click();
    return true;
  },selector,text),6500,'enabled '+(text || selector));
}
async function menu(args,kind,text) {
  await tree(args,kind,'contextmenu',kind==='connection'?title:'b3.sqlite');
  await click(args,'.database-object-menu [role=menuitem]',text);
}
async function waitTree(args,selected=true) {
  await args.until(async()=>{
    const view=await args.call(inspect);
    return view.connected && view.tree && (!selected || view.selected);
  },8500,'connected tree and selected fixture table');
}
async function setup(args, mode) {
  const fixture = await requireHarness(args,mode);
  fixture.id = await args.call(installFixture,fixture.sqlite,title,null);
  await args.nav('/database');
  await tree(args,'connection','dblclick',title);
  await tree(args,'database','dblclick','b3.sqlite');
  await tree(args,'tables','dblclick',null);
  await tree(args,'table','click','b3_record');
  await waitTree(args);
  await check(args,'connected',{disk:fixture.snapshot()});
  await markers(args,{sqlite:1, connect_database:1, open_database_session:0, start_database_query:0});
  await args.state('database-tree-open');
  return fixture;
}

async function query(args,sql,expected) {
  const {call,cdp,until,delay}=args;
  const previous=await call(()=>window.__b3.queries);
  await until(()=>call(()=>{
    const editor=document.querySelector('.database-page .cm-content[contenteditable=true]');
    if (!editor || editor.getBoundingClientRect().height<=0) return false;
    editor.focus();
    return document.activeElement===editor;
  }),6500,'SQL editor focus');
  for(const type of ['keyDown','keyUp']) await cdp('Input.dispatchKeyEvent',{
    type,key:'a',code:'KeyA',windowsVirtualKeyCode:65,nativeVirtualKeyCode:65,modifiers:2,
  });
  await cdp('Input.insertText',{text:sql});
  await until(()=>call(sql=>[...document.querySelectorAll('.database-page .cm-content .cm-line')].map(el=>el.textContent).join('\n')===sql,sql),
    4000,'exact SQL in CodeMirror');
  await delay(75);
  await call(sql=>{window.__b3.sql=sql;},sql);
  await click(args,'.database-query-toolbar button','运行');
  await until(async()=>{
    const view=await call(inspect);
    if(view.unexpected || view.changes || view.error) throw Error('Unexpected SQL, new session or '+(view.error ?? 'query error'));
    return view.queries===previous+1 && view.terminal===view.queries && view.outcome==='completed';
  },7000,'one completed statement');
  if (expected !== null) await until(()=>call(value=>{
    const cells=document.querySelectorAll('.database-results__cell');
    return cells.length===1 && cells[0].textContent===String(value);
  },expected),5500,'single exact SQLite result');
  await markers(args,{open_database_session:1,start_database_query:previous+1});
}

// Manual mode starts a transaction on the next statement. Return to automatic
// mode after explicit UI rollback so the final SELECT stays outside a transaction.
async function transactionAction(action) {
  if(!['begin','setManual','setAutoCommit'].includes(action))throw Error('Only fixture transaction setup is supported');
  const capture=window.__b3;
  const count=action==='setAutoCommit'?4:1;
  const expected=action==='setManual'?'manual':'autoCommit';
  const state=action==='begin'?'active':'idle';
  if (!capture.session || capture.queries!==count || capture.terminal!==count || capture.changes ||
      (await capture.connection())!=='connected') throw Error('No live isolated SQLite session');
  const channel = new capture.channelType();
  let timer;
  const done = new Promise((resolve,reject)=>{
    timer=setTimeout(()=>reject(Error('Transaction mode did not settle')),7000);
    channel.onmessage=frame=>{
      if (frame.payload.type!=='terminal') {
        void capture.data(capture.commands.ackDatabaseQuery(frame.taskId,frame.sequence)).catch(reject);
        return;
      }
      if(frame.payload.outcome!=='completed' || frame.payload.transaction.state!==state || frame.payload.transaction.mode!==expected || frame.payload.sessionClosed) {
        reject(Error('Unexpected transaction mode '+frame.payload.transaction.mode+' '+frame.payload.transaction.state+' '+(frame.payload.error?.code??frame.payload.outcome)));
      } else resolve(frame.taskId);
    };
  });
  try {
    const [task,terminal] = await Promise.all([
      capture.data(capture.commands.controlDatabaseTransaction({
        sessionId:capture.session, operationId:crypto.randomUUID(),action,
      },channel)),done,
    ]);
    if (task!==terminal) throw Error('Transaction command and terminal frame differed');
    const current=await capture.data(capture.commands.getDatabaseSessionStatus(capture.session));
    if(current.mode!==expected||current.state!==state)throw Error('Transaction state did not persist in the session');
    return current;
  } finally { clearTimeout(timer); }
}
function activeTransaction() {
  const capture=window.__b3;
  if (!capture?.session || capture.changes) throw Error('Original transaction owner no longer available');
  return capture.data(capture.commands.getDatabaseSessionStatus(capture.session)).then(status=>status.state);
}

async function closeQuery(args) {
  await click(args,'.database-query-tabs__item.is-active button.terminal-tab__close');
  await args.until(()=>args.call(()=>!document.querySelector('.database-page .cm-content')),5000,'closed SQLite query tab');
}
async function closeConnection(args, expectedConnects) {
  await menu(args,'connection','关闭连接');
  await click(args,'[role=alertdialog] button,[role=dialog] button','关闭连接');
  await args.until(async()=>{
    const view=await args.call(inspect);
    return view.disconnected && await args.call(()=>window.__b3.connection())==='disconnected';
  },9500,'connection release completed');
  await args.nav('/overview');
  await args.nav('/database');
  await args.delay(650);
  const after=await check(args,'disconnected');
  if (!after.disconnected || after.editor || after.file ||
      await args.call(()=>window.__b3.connection())!=='disconnected') throw Error('Explicit disconnect did not survive navigation');
  await markers(args,{connect_database:expectedConnects,close_database_connection:expectedConnects,open_database_session:1});
  await args.state('database-disconnected');
}


async function restoreTree(args,stage) {
  if (!legacy(args)) return waitTree(args);
  await args.until(async()=> (await args.call(inspect)).connected,7000,'legacy connection state');
  await args.delay(350);
  const actual=await check(args,'legacy-tree-'+stage);
  if (!actual.tree) {
    // Legacy drops the selection. Record it before explicit navigation; only
    // reopen nodes already connected so no new server request is authorised.
    if (!await args.call(()=>!!document.querySelector('.database-tree__title[data-kind=database]'))) {
      await tree(args,'connection','dblclick',title);
    }
    if (!await args.call(()=>!!document.querySelector('.database-tree__title[data-object-kind=tables]'))) {
      await tree(args,'database','dblclick','b3.sqlite');
    }
    await tree(args,'tables','dblclick',null);
  }
  if (!actual.selected) await tree(args,'table','click','b3_record');
  await waitTree(args);
}
async function restoreConnection(args,fixture) {
  const {nav,hide,delay,restore,call,holdMs=126000,until}=args;
  await nav('/overview');
  const away=await check(args,'tree-released');
  if (!legacy(args) && (away.page || away.resources?.retainedViews)) throw Error('Idle database view retained during navigation');
  await nav('/database');
  await restoreTree(args,'after-navigation');
  const before=await check(args,'tree-returned');
  await markers(args,{connect_database:1,open_database_session:0,start_database_query:0});
  await hide();
  if (!legacy(args)) await until(async()=> (await call(inspect)).handoff,6500,'database tree receipt');
  const hidden=await check(args,'tree-hidden');
  if (!legacy(args) && (hidden.page || hidden.resources?.retainedViews || hidden.resources?.activeViews)) throw Error('Idle tree stayed mounted');
  await delay(holdMs);
  await restore();
  await call(installFixture,fixture.sqlite,title,fixture.id);
  await restoreTree(args,'after-wake');
  const after=await check(args,'tree-after-wake',{disk:fixture.snapshot()});
  if ((!legacy(args) && holdMs>=120000 && (after.origin===before.origin || !after.renewed)) ||
      await call(()=>window.__b3.connection())!=='connected') throw Error('Idle tree did not restore its existing host connection');
  await markers(args,{sqlite:1,connect_database:1,open_database_session:0,start_database_query:0,close_database_connection:0});
  await args.state('database-tree-restored');
}

async function cancelImport(args,fixture) {
  const {call,until,hide,restore,r,delay}=args;
  await menu(args,'database','运行 SQL 文件');
  const holder=fixture.lock();
  let locked=false;
  try {
    // Bound the test by the product's 5 s SQLite busy timeout. No app code
    // sleeps and no production connection is touched. Release after Cancel.
    holder.exec('BEGIN IMMEDIATE;');
    locked=true;
    await click(args,'.database-file-task-dialog button','选择 SQL 文件');
    await until(async()=>{
      const value=await call(inspect);
      if (value.fileError) throw Error('Import rejected: '+value.fileError);
      return value.hasTask && value.fileState;
    },2500,'isolated import progress');
    const started=await check(args,'import-started');
    await hide();
    const detached=await check(args,'import-hidden');
    if (detached.cancels || (!legacy(args) && (detached.page || detached.file || detached.resources?.pending ||
        detached.resources?.retainedViews || !detached.handoff))) throw Error('Import did not detach cleanly');
    await restore();
    await until(async()=>{
      const value=await call(inspect);
      return value.file && value.hasTask && (legacy(args) || value.resumes>=1);
    },1800,'reattached file operation');
    const resumed=await check(args,'import-returned');
    if (resumed.origin!==started.origin || resumed.starts!==1 || resumed.cancels) throw Error('Import identity changed');
    await click(args,'.database-file-task-dialog button','取消操作');
    await until(()=>count(r,'cancel_database_file_task')===1,1200,'native cancellation');
    await delay(95);
    holder.exec('ROLLBACK;');
    locked=false;
  } finally {
    if (locked) holder.exec('ROLLBACK;');
    holder.close();
  }
  await until(async()=>{
    const value=await call(inspect);
    if (value.fileState==='操作失败。' || value.fileState==='操作已完成。') throw Error('Import reached the wrong terminal outcome');
    return value.fileState==='操作已取消。';
  },7500,'terminal cancellation');
  const cancelled=await check(args,'import-cancelled',{disk:fixture.snapshot()});
  if (cancelled.cancels!==1 || cancelled.starts!==1 || (!legacy(args) && cancelled.resumes<1)) throw Error('Import cancellation did not match original operation');
  await markers(args,{script:1,start_database_script:1,cancel_database_file_task:1,start_database_query:0,connect_database:1});
  await click(args,'.database-file-task-dialog .dialog-actions button','关闭');
  await until(()=>call(()=>!document.querySelector('.database-file-task-dialog')),4000,'file dialog closed');
  await args.state('database-import-cancelled');
}

async function injectDisconnection(args) {
  // Close the isolated host connection away from the tree, leaving its stale
  // expansion intact. This models loss of that host connection, not network I/O.
  await args.nav('/overview');
  const result=await args.call(async()=>{
    const {connection,data,commands,id}=window.__b3;
    if (await connection()!=='connected') return false;
    await data(commands.closeDatabaseConnection(id));
    return await connection()==='disconnected';
  });
  if (!result) throw Error('Could not isolate a detached connection change');
  await args.nav('/database');
  await args.until(async()=> (await args.call(inspect)).disconnected,9500,'external closure reflected in tree');
  await args.delay(1000);
  const after=await check(args,'stale-tree-after-host-close');
  if (after.connected || after.tree || await args.call(()=>window.__b3.connection())!=='disconnected') {
    throw Error('Tree reconnected without an explicit action');
  }
  await markers(args,{connect_database:1,close_database_connection:1,start_database_query:0});
  await menu(args,'connection','连接');
  await args.until(async()=> (await args.call(inspect)).connected,8500,'explicit connection');
  await markers(args,{connect_database:2,close_database_connection:1,start_database_query:0});
}

export async function databaseScenario(args) {
  const fixture=await setup(args,'database');
  await restoreConnection(args,fixture);
  await cancelImport(args,fixture);
  await injectDisconnection(args);
  await menu(args,'database','新建查询');
  await query(args,readMarker,original);
  const value=await check(args,'explicit-read',{disk:fixture.snapshot()});
  if (value.queries!==1 || value.terminal!==1) throw Error('Explicit read count differed');
  await closeQuery(args);
  await closeConnection(args,2);
  await markers(args,{start_database_query:1,control_database_transaction:0,script:1,start_database_script:1,cancel_database_file_task:1});
  await check(args,'database-verified',{disk:fixture.snapshot()});
}

async function exportDuringTransaction(args,fixture) {
  const {hide,restore,call,until,delay,holdMs=126000}=args;
  await menu(args,'database','导出数据库');
  await click(args,'.database-file-task-dialog button','选择保存位置');
  await until(async()=>{
    const value=await call(inspect);
    if (value.fileError) throw Error('Export rejected: '+value.fileError);
    return value.hasTask;
  },6500,'SQLite export admission');
  const before=await check(args,'export-admitted');
  await hide();
  const hidden=await check(args,'transaction-hidden',{disk:fixture.snapshot()});
  if ((!legacy(args) && (hidden.file || !hidden.resources?.retainedViews || !hidden.resources?.dirty || hidden.handoff)) ||
      !hidden.page || await call(activeTransaction)!=='active') throw Error('Uncommitted transaction not protected');
  await delay(holdMs);
  // This call intentionally precedes restore. An unexpectedly destroyed
  // renderer would invalidate the test even if a replacement could reconnect.
  const stillHidden=await check(args,'transaction-still-protected',{disk:fixture.snapshot()});
  if (stillHidden.origin!==before.origin || (!legacy(args) && !stillHidden.resources?.dirty) ||
      await call(activeTransaction)!=='active') throw Error('Transaction interrupted before restore');
  await restore();
  await until(async()=>{
    const value=await call(inspect);
    if (value.fileState==='操作失败。' || value.fileState==='操作已取消。') throw Error('Export failed');
    return value.fileState==='操作已完成。' && (legacy(args) || value.resumes>0);
  },10000,'original export terminal reattached');
  if (!existsSync(fixture.output) || !samePath(realpathSync.native(fixture.output),fixture.output)) throw Error('Export unavailable');
  const exported=verifyExport(readFileSync(fixture.output,'utf8'));
  const result=await check(args,'export-restored',{exported,disk:fixture.snapshot()});
  if (result.origin!==before.origin || result.starts!==1 || result.cancels || result.queries!==3 ||
      result.terminal!==3 || await call(activeTransaction)!=='active') throw Error('Query was replayed or lost its transaction');
  await markers(args,{export:1,start_database_export:1,connect_database:1,open_database_session:1,start_database_query:3,
    control_database_transaction:1,cancel_database_file_task:0,close_database_connection:0});
  await click(args,'.database-file-task-dialog .dialog-actions button','关闭');
  await until(()=>call(()=>!document.querySelector('.database-file-task-dialog')),4000,'export dialog closed');
  await args.state('database-export-complete');
}

async function openTransaction(args,mode) {
  const fixture=await setup(args,mode);
  await menu(args,'database','新建查询');
  await query(args,readMarker,original);
  const control=explicitBegin(args)?'begin':'setManual';
  const modeStatus=await args.call(transactionAction,control);
  args.r.checks.push({tag:'b3-transaction-start',control,...modeStatus});
  await query(args,writeMarker,null);
  await query(args,readMarker,edited);
  const modified=await check(args,'transaction-uncommitted',{disk:fixture.snapshot(),sessionHasEditedValue:true});
  if (!modified.rollback || await args.call(activeTransaction)!=='active') throw Error('Rollback control or transaction missing');
  await args.state('database-uncommitted');
  return fixture;
}

async function rollbackTransaction(args,fixture,exported) {
  await query(args,readMarker,edited);
  await check(args,'same-session-after-wake',{disk:fixture.snapshot(),sessionHasEditedValue:true});
  await click(args,'.database-query-toolbar button','回滚');
  await args.until(async()=>!(await args.call(inspect)).rollback && await args.call(activeTransaction)==='idle',7000,'explicit rollback');
  if(!explicitBegin(args))await args.call(transactionAction,'setAutoCommit');
  await query(args,readMarker,original);
  const rolledBack=await check(args,'rolled-back',{disk:fixture.snapshot(),sessionHasOriginalValue:true});
  if (rolledBack.rollback || rolledBack.queries!==5 || rolledBack.terminal!==5) throw Error('Rollback not reflected in original session');
  await closeQuery(args);
  await closeConnection(args,1);
  await markers(args,{start_database_query:5,control_database_transaction:explicitBegin(args)?2:3,export:Number(exported),start_database_export:Number(exported)});
  await check(args,'transaction-verified',{disk:fixture.snapshot()});
}


export async function transactionScenario(args) {
  const fixture=await openTransaction(args,'transaction');
  await exportDuringTransaction(args,fixture);
  await rollbackTransaction(args,fixture,true);
}

export async function startMixedDatabase(args) {
  if (args.mode!=='mixed' || legacy(args)) throw Error('Mixed workload requires the updated isolated build');
  const fixture=await openTransaction(args,'mixed');
  const origin=await args.call(()=>performance.timeOrigin);
  return {
    async verify() {
      const view=await check(args,'mixed-database-protected',{disk:fixture.snapshot()});
      if (view.origin!==origin || view.queries!==3 || !view.page || await args.call(activeTransaction)!=='active') {
        throw Error('Mixed workload lost its original SQLite session');
      }
      await markers(args,{connect_database:1,open_database_session:1,start_database_query:3,control_database_transaction:1});
    },
    async finish() {
      await args.nav('/database');
      await rollbackTransaction(args,fixture,false);
    },
  };
}
