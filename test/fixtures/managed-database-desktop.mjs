// Optional native WebView2 acceptance fixture. Requires an isolated application identifier,
// disposable MySQL on 23317, and a task-owned CDP endpoint; never part of pnpm check.
import { writeFileSync } from 'node:fs';
import { setTimeout as sleep } from 'node:timers/promises';
const mode = process.argv[2] ?? 'inspect';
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
  if(!['inspect','create','budget','releaseBudget','restart','states'].includes(mode))throw Error('unknown acceptance mode');
  const target=await waitFor(async()=>{
    try { return (await (await fetch(`http://127.0.0.1:${process.env.P1_CDP_PORT ?? '19874'}/json/list`,{signal:AbortSignal.timeout(2000)})).json()).find(p=>p.url?.startsWith('http://127.0.0.1:1433')); } catch { return null; }
  },'owned webview',30000);
  ws=new WebSocket(target.webSocketDebuggerUrl);
  await new Promise((resolve,reject)=>{ws.addEventListener('open',resolve,{once:true});ws.addEventListener('error',reject,{once:true});});
  ws.addEventListener('message',event=>{const value=JSON.parse(event.data);const item=pending.get(value.id);if(item){pending.delete(value.id);clearTimeout(item.timer);value.error?item.reject(Error(value.error.message)):item.resolve(value.result);}});
  function send(method,params={}) {return new Promise((resolve,reject)=>{if(pending.size>=8){reject(Error('CDP request budget exceeded'));return;}const id=++sequence;const timer=setTimeout(()=>{pending.delete(id);reject(Error(`CDP timeout ${method}`));},20000);pending.set(id,{resolve,reject,timer});ws.send(JSON.stringify({id,method,params}));});}
  async function evaluate(expression) {const value=await send('Runtime.evaluate',{expression,awaitPromise:true,returnByValue:true,replMode:true});if(value.exceptionDetails)throw Error(value.exceptionDetails.exception?.description??value.exceptionDetails.text);return value.result?.value;}
  async function check(name,expression) {const ok=await evaluate(expression);if(!ok)throw Error(`assertion failed: ${name}`);checks.push({name,passed:true});}
  await send('Runtime.enable'); await send('DOM.enable'); await send('CSS.enable'); await send('Page.enable');
  await evaluate(`window.__p1={
    visible:e=>!!(e && e.getClientRects().length),
    click(text,root=document){const element=[...root.querySelectorAll('button,a')].find(e=>this.visible(e)&&e.textContent.trim()===text);if(!element)throw Error('button missing: '+text);element.click();},
    set(label,value){const element=[...document.querySelectorAll('label.field-label')].find(e=>e.textContent.trim().startsWith(label))?.querySelector('input,textarea');if(!element)throw Error('field missing: '+label);const proto=element.tagName==='TEXTAREA'?HTMLTextAreaElement.prototype:HTMLInputElement.prototype;Object.getOwnPropertyDescriptor(proto,'value').set.call(element,value);element.dispatchEvent(new Event('input',{bubbles:true}));},
    async commands(){return (await import('/src/lib/ipc/bindings.ts')).commands;},
    async profiles(){const r=await(await this.commands()).listDatabaseConnections();if(r.status!=='ok')throw Error(r.error.code);return r.data;}
  };`);
  if(mode!=='inspect') {
    await waitFor(()=>evaluate(`!!document.querySelector('.app-shell')`),'React desktop shell',30000);
    await check('only isolated fixture connections are present', `(await __p1.profiles()).every(p=>p.config.host==='127.0.0.1'&&p.config.port===23317&&p.config.username==='toolbox_gui'&&(p.config.name==='P1 GUI'||p.config.name.startsWith('P1 GUI 副本 ')||p.config.name.startsWith('P1 budget ')))`);
  }
  if(mode==='inspect') {
    console.log(JSON.stringify({title:await evaluate('document.title'),profiles:await evaluate(`(await __p1.profiles()).map(p=>({name:p.config.name.startsWith('P1 ')?p.config.name:'non-fixture',hostMatches:p.config.host==='127.0.0.1',port:p.config.port,userMatches:p.config.username==='toolbox_gui',state:p.state}))`)}));
  } else if(mode==='budget') {
    stage='native connection budget';
    await evaluate(`const api=await __p1.commands();const original=(await __p1.profiles())[0];if(original.state!=='connected'){const c=await api.connectDatabase(original.id);if(c.status!=='ok')throw Error(c.error.code);}for(let i=1;i<8;i++){const saved=await api.saveDatabaseConnection({id:null,config:{...original.config,name:'P1 budget '+i,autoConnect:false},password:{type:'clear'}});if(saved.status!=='ok')throw Error(saved.error.code);const connected=await api.connectDatabase(saved.data.id);if(connected.status!=='ok')throw Error(connected.error.code);}const overflow=await api.saveDatabaseConnection({id:null,config:{...original.config,name:'P1 budget overflow',autoConnect:false},password:{type:'clear'}});const blocked=await api.connectDatabase(overflow.data.id);if(blocked.status!=='error'||blocked.error.code!=='database.limit_exceeded')throw Error('ninth connection not blocked');`);
    await check('eight real active connections and ninth rejected',`(await __p1.profiles()).filter(p=>p.state==='connected').length===8`);
    console.log(JSON.stringify({stage,checks}));
  } else if(mode==='releaseBudget') {
    stage='native budget release';
    await evaluate(`const api=await __p1.commands();for(const p of await __p1.profiles()){const closed=await api.closeDatabaseConnection(p.id);if(closed.status!=='ok')throw Error(closed.error.code);if(p.config.name!=='P1 GUI'){const removed=await api.deleteDatabaseConnection(p.id);if(removed.status!=='ok')throw Error(removed.error.code);}}`);
    await check('all connections closed and only original metadata retained',`(()=>false)() || (await __p1.profiles()).length===1&&(await __p1.profiles())[0].state==='disconnected'`);
    console.log(JSON.stringify({stage,checks}));
  } else if(mode==='create') {
    stage='navigate'; await evaluate(`__p1.click('数据库')`);
    await waitFor(()=>evaluate(`!!document.querySelector('.database-page')`),'database page');
    await check('isolated profile store starts empty',`(await __p1.profiles()).length===0`);
    stage='new connection'; await evaluate(`__p1.click('新建连接')`);
    await waitFor(()=>evaluate(`!!document.querySelector('[role=dialog]')`),'connection dialog');
    await evaluate(`__p1.set('连接名称','P1 GUI'); __p1.set('主机名','127.0.0.1'); __p1.set('端口','23317'); __p1.set('用户名','toolbox_gui'); __p1.set('备注','native acceptance');document.querySelector('[role=switch]').click();`);
    await sleep(100);
    stage='test connection'; await evaluate(`__p1.click('测试连接并读取数据库')`);
    await waitFor(()=>evaluate(`[...document.querySelectorAll('[role=status]')].some(e=>e.textContent.includes('连接成功'))`),'successful real mysql test');
    checks.push({name:'test connection through actual desktop IPC',passed:true});
    await evaluate(`const box=[...document.querySelectorAll('input[type=checkbox]')].find(e=>e.parentElement.textContent.trim()==='toolbox_p1');if(!box)throw Error('database checkbox absent');box.click();`);
    await sleep(100); await evaluate(`__p1.click('保存')`);
    await waitFor(()=>evaluate(`!document.querySelector('[role=dialog]') && document.body.innerText.includes('P1 GUI')`),'saved connection');
    await check('saved scope and autoconnect',`(await __p1.profiles()).some(p=>p.config.name==='P1 GUI'&&p.hasPassword&&p.config.autoConnect&&p.config.visibleDatabases.join()==='toolbox_p1')`);
    await evaluate(`document.querySelector('.database-page__connection').click()`);
    await waitFor(()=>evaluate(`!!document.querySelector('.database-page__content h2')`),'selected connection');
    await evaluate(`__p1.click('连接')`);
    await waitFor(()=>evaluate(`document.querySelector('.database-page__databases')?.textContent.includes('toolbox_p1')`),'connected database list');
    await check('only selected database displayed',`document.querySelectorAll('.database-page__databases li').length===1`);
    stage='edit keep password'; await evaluate(`__p1.click('编辑')`);
    await check('old password not displayed',`!document.querySelector('[role=dialog] input[type=password]')`);
    await evaluate(`__p1.set('备注','updated through UI');__p1.click('保存')`);
    await waitFor(()=>evaluate(`!document.querySelector('[role=dialog]')`),'edit saved');
    await check('editing closes active connection',`(await __p1.profiles())[0].state==='disconnected'`);
    await evaluate(`__p1.click('连接')`);
    await waitFor(()=>evaluate(`document.querySelector('.database-page__databases')?.textContent.includes('toolbox_p1')`),'reconnect after saved edit');
    stage='copy'; await evaluate(`__p1.click('复制')`);
    await waitFor(()=>evaluate(`!!document.querySelector('[role=dialog]')`),'copy dialog');
    await check('copy clears credentials and auto-connect',`(await __p1.profiles()).some(p=>p.config.name!=='P1 GUI'&&!p.hasPassword&&!p.config.autoConnect)`);
    await evaluate(`__p1.click('取消',document.querySelector('[role=dialog]'))`);
    await waitFor(()=>evaluate(`!document.querySelector('[role=dialog]')`),'copy cancel');
    stage='delete copy'; await evaluate(`__p1.click('删除连接')`);
    await waitFor(()=>evaluate(`!!document.querySelector('[role=alertdialog]')`),'delete confirmation');
    await check('delete confirmation names local config and keeps server data',`document.querySelector('[role=alertdialog]').textContent.includes('副本')&&document.querySelector('[role=alertdialog]').textContent.includes('数据库服务器上的数据会保留')`);
    await evaluate(`__p1.click('删除',document.querySelector('[role=alertdialog]'))`);
    await waitFor(()=>evaluate(`!document.querySelector('[role=alertdialog]')`),'copy deleted');
    await check('copy deleted independently',`(await __p1.profiles()).length===1`);
    console.log(JSON.stringify({stage,checks}));
  } else if(mode==='states') {
    stage='interaction and minimum viewport';
    if(!await evaluate(`!!document.querySelector('.database-page')`))await evaluate(`__p1.click('数据库')`);
    await waitFor(()=>evaluate(`!!document.querySelector('.database-page__connection')`),'connection list');
    await evaluate(`document.querySelector('.database-page__connection').click()`);
    await waitFor(()=>evaluate(`!!document.querySelector('.database-page__edit')`),'selected connection');
    const doc=await send('DOM.getDocument');
    for(const selector of ['.database-page__edit','.database-page__delete','.database-page__connection']) {
      const {nodeId}=await send('DOM.querySelector',{nodeId:doc.root.nodeId,selector});
      for(const pseudo of ['hover','active','focus-visible']) {
        await send('CSS.forcePseudoState',{nodeId,forcedPseudoClasses:[pseudo]});
        await check(`${selector} ${pseudo} style resolves`, `(()=>{const e=document.querySelector('${selector}');const s=getComputedStyle(e);return s.color!==s.backgroundColor&&(('${pseudo}'!=='focus-visible')||parseFloat(s.outlineWidth)>0||s.boxShadow!=='none');})()`);
      }
      await send('CSS.forcePseudoState',{nodeId,forcedPseudoClasses:[]});
    }
    await evaluate(`__p1.click('编辑')`);
    await waitFor(()=>evaluate(`!!document.querySelector('[role=dialog]')`),'state dialog');
    for(const theme of ['light','dark']) {
      await evaluate(`(await import('/src/stores/ui-store.ts')).useUiStore.getState().setTheme('${theme}')`);
      await waitFor(()=>evaluate(`document.documentElement.dataset.theme==='${theme}'`),theme);
      await evaluate(`document.querySelector('.database-connection-dialog textarea').focus()`);
      await check(`${theme} notes focus and border`, `(()=>{const s=getComputedStyle(document.querySelector('.database-connection-dialog textarea'));return parseFloat(s.borderTopWidth)>0&&(parseFloat(s.outlineWidth)>0||s.boxShadow!=='none');})()`);
      await evaluate(`document.activeElement.blur()`);await sleep(150);
      const shot=await send('Page.captureScreenshot',{format:'png'});writeFileSync(`${process.env.TEMP}/tools-desktop-p1-${theme}.png`,Buffer.from(shot.data,'base64'));
    }
    await evaluate(`const f=document.querySelector('.database-connection-dialog fieldset');f.disabled=true;`);
    await check('disabled controls retain feedback',`getComputedStyle(document.querySelector('.database-connection-dialog textarea')).opacity!=='1'`);
    await evaluate(`document.querySelector('.database-connection-dialog fieldset').disabled=false`);
    await send('Emulation.setDeviceMetricsOverride',{width:960,height:640,deviceScaleFactor:1.5,mobile:false});
    await check('minimum viewport dialog remains contained and scrollable',`(()=>{const d=document.querySelector('.database-connection-dialog');const r=d.getBoundingClientRect();d.scrollTop=d.scrollHeight;const a=d.querySelector('.dialog-actions').getBoundingClientRect();return r.left>=0&&r.right<=innerWidth&&r.top>=0&&r.bottom<=innerHeight&&a.bottom<=innerHeight;})()`);
    await send('Emulation.clearDeviceMetricsOverride');
    await evaluate(`__p1.click('取消',document.querySelector('[role=dialog]'));(async()=>{(await import('/src/stores/ui-store.ts')).useUiStore.getState().setTheme('system')})()`);
    console.log(JSON.stringify({stage,checks}));
  } else if(mode==='restart') {
    stage='restart autoconnect';
    await waitFor(()=>evaluate(`(async()=>{const p=await __p1.profiles();const original=p.find(x=>x.config.name==='P1 GUI');return original?.state==='connected'&&original.config.note==='updated through UI'&&p.filter(x=>x.state==='connected').length===1;})()`),'startup restore and auto-connect');
    checks.push({name:'restart restores protected config and auto-connects without file page',passed:true});
    await evaluate(`const api=await __p1.commands();for(const p of await __p1.profiles()){if(p.config.name.startsWith('P1 budget ')){const r=await api.deleteDatabaseConnection(p.id);if(r.status!=='ok')throw Error(r.error.code);}}`);
    await evaluate(`__p1.click('数据库')`); await waitFor(()=>evaluate(`!!document.querySelector('.database-page__connection')`),'restored UI');
    await evaluate(`document.querySelector('.database-page__connection').click()`);
    await waitFor(()=>evaluate(`document.querySelector('.database-page__databases')?.textContent.includes('toolbox_p1')`),'restored selected database');
    await check('restored password never enters frontend DTO',`!JSON.stringify(await __p1.profiles()).includes('protectedPassword')`);
    for(const theme of ['light','dark']) {
      await evaluate(`(await import('/src/stores/ui-store.ts')).useUiStore.getState().setTheme('${theme}')`);
      await waitFor(()=>evaluate(`document.documentElement.dataset.theme==='${theme}'`),theme);
      await evaluate(`__p1.click('编辑')`); await waitFor(()=>evaluate(`!!document.querySelector('[role=dialog]')`),'theme dialog');
      await sleep(150);
      const shot=await send('Page.captureScreenshot',{format:'png'});writeFileSync(`${process.env.TEMP}/tools-desktop-p1-${theme}.png`,Buffer.from(shot.data,'base64'));
      await check(`${theme} dialog actions remain visible`, `(()=>{const r=document.querySelector('.database-connection-dialog .dialog-actions').getBoundingClientRect();return r.top>=0&&r.bottom<=innerHeight;})()`);
      await evaluate(`__p1.click('取消',document.querySelector('[role=dialog]'))`);
    }
    await evaluate(`(await import('/src/stores/ui-store.ts')).useUiStore.getState().setTheme('system')`);
    for(const scheme of ['dark','light']) {await send('Emulation.setEmulatedMedia',{features:[{name:'prefers-color-scheme',value:scheme}]});await waitFor(()=>evaluate(`document.documentElement.dataset.theme==='${scheme}'`),'system '+scheme);checks.push({name:'System follows '+scheme,passed:true});}
    await check('single global bottom status bar',`document.querySelectorAll('.bottom-status-bar').length===1 && document.getElementById('bottom-status-bar-left-slot').textContent.includes('P1 GUI') && document.getElementById('bottom-status-bar-right-slot').textContent.trim()===''`);
    await evaluate(`__p1.click('关闭连接')`);
    await waitFor(()=>evaluate(`(async()=>{return (await __p1.profiles())[0].state==='disconnected';})()`),'close from UI');
    checks.push({name:'close connection reaches disconnected',passed:true});
    console.log(JSON.stringify({stage,checks}));
  }
  writeFileSync(`${process.env.TEMP}/tools-desktop-p1-${mode}-checks.json`,JSON.stringify({stage,checks}));
} catch(error) {console.error(JSON.stringify({stage,error:String(error.message).slice(0,1400),checks}));process.exitCode=1;}
finally {for(const item of pending.values())clearTimeout(item.timer);ws?.close();}
