// Runs with Windows Node against the native app started by DeveloperToolbox-Dev.cmd.
// Only fixture collection records are created; results go to stdout, not report files.
import assert from "node:assert/strict";
import { createServer } from "node:http";
import { createServer as createHttpsServer } from "node:https";
import { readFileSync, writeFileSync, openSync, ftruncateSync, writeSync, closeSync } from "node:fs";
import { spawn } from "node:child_process";
import { join } from "node:path";
import { createHash } from "node:crypto";

const endpoint = "http://127.0.0.1:9222";
const pages = await fetch(`${endpoint}/json/list`).then(response => response.json());
const page = pages.find(item => item.type === "page" && item.url.startsWith("http://127.0.0.1:1420"));
assert.ok(page, "native toolbox page is available");
let socket;
let sequence = 0;
const pending = new Map();
function receiveCdp(event) {
  const message = JSON.parse(event.data);
  const request = pending.get(message.id);
  if (!request) return;
  pending.delete(message.id);
  clearTimeout(request.timeout);
  if (message.error) request.reject(new Error(message.error.message));
  else request.resolve(message.result);
}
async function connectCdp() {
  if(socket?.readyState===1)return;
  socket=new WebSocket(page.webSocketDebuggerUrl);socket.addEventListener('message',receiveCdp);
  await new Promise((resolve,reject)=>{const timer=setTimeout(()=>reject(new Error('Owned debugger connect timed out')),10000);socket.addEventListener('open',()=>{clearTimeout(timer);resolve();},{once:true});socket.addEventListener('error',error=>{clearTimeout(timer);reject(error);},{once:true});});
}
async function disconnectCdp() {
  if(socket.readyState===3)return;
  await new Promise((resolve,reject)=>{const timer=setTimeout(()=>reject(new Error('Owned debugger disconnect timed out')),5000);socket.addEventListener('close',()=>{clearTimeout(timer);resolve();},{once:true});socket.close();});
}
await connectCdp();
function cdp(method, params = {}) {
  return new Promise((resolve, reject) => {
    const id = ++sequence;
    const timeout = setTimeout(() => { pending.delete(id); reject(new Error(`CDP timeout: ${method}`)); }, 15_000);
    pending.set(id, { resolve, reject, timeout });
    socket.send(JSON.stringify({ id, method, params }));
  });
}
async function evaluate(expression) {
  const result = await cdp("Runtime.evaluate", { expression, awaitPromise: true, returnByValue: true });
  if (result.exceptionDetails) throw new Error(result.exceptionDetails.exception?.description ?? result.exceptionDetails.text);
  return result.result.value;
}
const delay = milliseconds => new Promise(resolve => setTimeout(resolve, milliseconds));
async function wait(expression, timeoutMs = 30_000) {
  const deadline = Date.now() + timeoutMs;
  while (Date.now() < deadline) {
    if (await evaluate(expression)) return;
    await delay(60);
  }
  throw new Error(`Condition did not become true: ${expression}`);
}
const literal = value => JSON.stringify(value);
async function click(selector) {
  await wait(`!!document.querySelector(${literal(selector)}) && !document.querySelector(${literal(selector)}).disabled && document.querySelector(${literal(selector)}).getBoundingClientRect().width > 0`);
  await evaluate(`document.querySelector(${literal(selector)}).click()`);
}
async function text(selector, value) {
  await evaluate(`{ const input = document.querySelector(${literal(selector)}); input.focus(); input.select(); }`);
  await cdp("Input.insertText", { text: value });
  await evaluate(`new Promise(resolve => requestAnimationFrame(resolve))`);
}
async function command(name, args) {
  return evaluate(`(async () => { const { commands } = await import('/src/lib/ipc/bindings.ts'); const result = await commands[${literal(name)}](...${literal(args)}); if (result.status !== 'ok') throw new Error(result.error.code + ': ' + result.error.message); return result.data; })()`);
}
async function navigate() {
  await wait(`!!document.getElementById('root')?.childElementCount`,90_000);
  if(await evaluate(`!!document.querySelector('.api-collections')?.getBoundingClientRect().width&&!!document.querySelector('.collection-sidebar-tools button')`)){if(await evaluate(`!!document.querySelector('.collection-sidebar-tools input[type=search]')?.value`)){await text('.collection-sidebar-tools input[type=search]','');await wait(`document.querySelector('.collection-sidebar').dataset.search==='false'`);}return;}
  await evaluate(`(async () => { const {useWorkspaceTabsStore} = await import('/src/stores/workspace-tabs-store.ts'); useWorkspaceTabsStore.getState().openTab('/api'); })()`);
  await wait(`(()=>{const entry=[...document.querySelectorAll('button')].find(element=>element.textContent.trim()==='接口'&&!element.closest('.api-capture')&&element.getBoundingClientRect().width>0);if(!entry)return false;entry.click();return true;})()`);
  await wait(`!!document.querySelector('.capture-collection')`, 90_000);
  await click(".capture-collection");
  await wait(`!!document.querySelector('.collection-sidebar-tools button')`,90_000);
  if (await evaluate(`!!document.querySelector('.collection-sidebar-tools input[type=search]')?.value`)) {
    await text('.collection-sidebar-tools input[type=search]','');
    await wait(`document.querySelector('.collection-sidebar').dataset.search==='false'`);
  }
}
async function createFromDialog(name) {
  await wait(`!!document.querySelector('.text-entry-dialog input')`);
  await text(".text-entry-dialog input", name);
  await click(".text-entry-dialog button[type=submit]");
  await wait(`!document.querySelector('.text-entry-dialog') && document.querySelector('.collection-tab[data-selected=true] [role=tab]')?.textContent.includes(${literal(name)})`);
  await evaluate(`new Promise(resolve=>requestAnimationFrame(()=>requestAnimationFrame(resolve)))`);
}
async function contextCreate(parentName, kind, name) {
  const found = await evaluate(`{ const name = [...document.querySelectorAll('.collection-tree-name')].find(element => element.textContent === ${literal(parentName)}); if (!name) false; else { const title = name.closest('.collection-tree-title'); const box = title.getBoundingClientRect(); title.dispatchEvent(new MouseEvent('contextmenu', {bubbles:true,cancelable:true,button:2,clientX:box.x+20,clientY:box.y+10})); true; } }`);
  assert.ok(found, "parent visible in the real tree");
  const label = kind === "folder" ? "新建文件夹" : kind === "http" ? "新建 HTTP" : "新建 WebSocket";
  await wait(`(()=>{const item=[...document.querySelectorAll('[role=menuitem]')].find(item=>item.textContent.includes(${literal(label)}));if(!item)return false;item.click();return true;})()`);
  await createFromDialog(name);
}
async function expand(name) {
  await evaluate(`{ const title = [...document.querySelectorAll('.collection-tree-name')].find(element => element.textContent === ${literal(name)}); const row = title.closest('.ant-tree-treenode'); if (row.getAttribute('aria-expanded') !== 'true') row.querySelector('.ant-tree-switcher').click(); }`);
}
async function openRecord(id) {
  const definition = await command("getApiCollectionDefinition", [id]);
  for (const ancestor of definition.ancestors) {
    const selector = `.collection-tree-title[data-node-id="${ancestor.id}"]`;
    await wait(`!!document.querySelector(${literal(selector)})`);
    await evaluate(`{const row=document.querySelector(${literal(selector)}).closest('.ant-tree-treenode');if(row.getAttribute('aria-expanded')!=='true')row.querySelector('.ant-tree-switcher').click();}`);
  }
  await click(`.collection-tree-title[data-node-id="${id}"]`);
  await wait(`!!document.querySelector('.collection-tab[data-node-id="${id}"][data-selected=true]')`);
  await evaluate("new Promise(resolve => requestAnimationFrame(resolve))");
  return definition;
}
async function point(selector, type = "mouseMoved") {
  const position = await evaluate(`{const b=document.querySelector(${literal(selector)}).getBoundingClientRect();({x:b.x+b.width/2,y:b.y+b.height/2});}`);
  await cdp("Input.dispatchMouseEvent", { type, ...position, ...(type === "mouseMoved" ? {} : { button: "left", clickCount: 1 }) });
}
async function states(requestId) {
  const queue = (await command("listApiCollectionNodes", [{parentId:null,offset:0,limit:100}])).items.filter(node => node.name.startsWith("接口集合验收-"));
  let opened = 0;
  while (queue.length) {
    assert.ok(opened++ < 24, "fixture tree remains bounded");
    const node = queue.shift();
    await openRecord(node.id);
    if (node.kind === "collection" || node.kind === "folder") queue.push(...(await command("listApiCollectionNodes", [{parentId:node.id,offset:0,limit:50}])).items);
  }
  await openRecord(requestId);
  assert.ok(await evaluate(`{const a=document.querySelector('.collection-tab[data-selected=true]').getBoundingClientRect(),b=document.querySelector('.collection-tab-list').getBoundingClientRect();a.left>=b.left-1&&a.right<=b.right+1;}`));
  pass("the selected tab remains visible in the tab strip");
  const original = await evaluate(`(async()=>(await import('/src/stores/ui-store.ts')).useUiStore.getState().theme)()`);
  try {
    for (const theme of ["light", "dark", "system"]) {
      await evaluate(`(async()=>(await import('/src/stores/ui-store.ts')).useUiStore.getState().setTheme(${literal(theme)}))()`);
      await delay(150);
      await cdp('Input.dispatchKeyEvent', { type:'keyDown', key:'Tab', code:'Tab', windowsVirtualKeyCode:9 });
      await cdp('Input.dispatchKeyEvent', { type:'keyUp', key:'Tab', code:'Tab', windowsVirtualKeyCode:9 });
      await evaluate(`document.querySelector('.collection-url-label input').focus()`);
      await wait(`{const e=document.querySelector('.collection-url-label input'),p=document.createElement('span');p.style.border='1px solid var(--ring)';e.parentElement.append(p);const expected=getComputedStyle(p).borderTopColor;p.remove();const s=getComputedStyle(e);e.matches(':focus-visible')&&s.borderTopColor===expected&&parseFloat(s.outlineWidth)===0&&s.boxShadow==='none';}`);
      pass(`${theme} input keeps the semantic single-border keyboard focus`);
      const save = ".collection-breadcrumb button[aria-label=保存接口配置]";
      assert.ok(await evaluate(`document.querySelector(${literal(save)}).disabled`));
      const before = await evaluate(`getComputedStyle(document.querySelector(${literal(save)})).backgroundColor`);
      await point(save);
      await delay(150);
      assert.equal(await evaluate(`getComputedStyle(document.querySelector(${literal(save)})).backgroundColor`), before);
      pass(`${theme} disabled save keeps its surface on hover`);
      const selected = ".collection-sidebar .ant-tree-node-selected";
      const selectedSurface = await evaluate(`getComputedStyle(document.querySelector(${literal(selected)})).backgroundColor`);
      await point(selected);
      await point(selected, "mousePressed");
      assert.equal(await evaluate(`getComputedStyle(document.querySelector(${literal(selected)})).backgroundColor`), selectedSurface);
      await point(selected, "mouseReleased");
      pass(`${theme} selected row takes precedence over hover and active`);
      await evaluate(`{const e=[...document.querySelectorAll('.collection-sidebar .ant-tree-node-content-wrapper:not(.ant-tree-node-selected)')].find(e=>{const r=e.getBoundingClientRect(),hit=document.elementFromPoint(r.x+r.width/2,r.y+r.height/2);return hit&&e.contains(hit);});if(!e)throw new Error('no hit-testable unselected fixture row');e.setAttribute('data-fixture-hover','true');}`);
      const normal = '.collection-sidebar [data-fixture-hover="true"]';
      await point(normal);
      await delay(200);
      assert.ok(await evaluate(`{const e=document.querySelector(${literal(normal)});const probe=document.createElement('span');probe.style.backgroundColor='var(--split-pane-item-hover)';e.append(probe);const expected=getComputedStyle(probe).backgroundColor;probe.remove();getComputedStyle(e).backgroundColor===expected;}`));
      pass(`${theme} unselected row uses the semantic hover surface`);
      await evaluate(`document.querySelector('[data-fixture-hover]')?.removeAttribute('data-fixture-hover')`);
    }
  } finally {
    await evaluate(`document.querySelectorAll('[data-fixture-hover]').forEach(e=>e.removeAttribute('data-fixture-hover'))`);
    await evaluate(`(async()=>(await import('/src/stores/ui-store.ts')).useUiStore.getState().setTheme(${literal(original)}))()`);
  }
}
let passed = 0;
function pass(message) { passed++; console.log(`PASS ${message}`); }
async function contextAction(id, label) {
  await evaluate(`{const e=document.querySelector('.collection-tree-title[data-node-id="${id}"]'),b=e.getBoundingClientRect();e.dispatchEvent(new MouseEvent('contextmenu',{bubbles:true,cancelable:true,button:2,clientX:b.x+15,clientY:b.y+10}));}`);
  await wait(`[...document.querySelectorAll('[role=menuitem]')].some(e=>e.textContent.trim()===${literal(label)}&&!e.hasAttribute('data-disabled'))`);
  const labels=await evaluate(`[...document.querySelectorAll('[role=menuitem]')].map(e=>e.textContent.trim())`);
  await evaluate(`[...document.querySelectorAll('[role=menuitem]')].find(e=>e.textContent.trim()===${literal(label)}).click()`);
  return labels;
}
async function drag(sourceId,targetId,placement) {
  // Run the native Tree's HTML5 event handlers, without calling React internals.
  for(const stage of ['start','enter','drop']) {
    await evaluate(`{const source=document.querySelector('.collection-tree-title[data-node-id="${sourceId}"]').closest('[draggable=true]'),target=document.querySelector('.collection-tree-title[data-node-id="${targetId}"]').closest('.ant-tree-node-content-wrapper'),b=${stage==='start' ? 'source' : 'target'}.getBoundingClientRect(),init={bubbles:true,cancelable:true,dataTransfer:new DataTransfer(),clientX:b.x+40,clientY:b.y+${placement === 'inside' ? 'b.height/2' : placement === 'after' ? 'b.height-1' : '1'}};${stage==='start' ? "source.dispatchEvent(new DragEvent('dragstart',init));" : stage==='enter' ? "target.dispatchEvent(new DragEvent('dragenter',init));target.dispatchEvent(new DragEvent('dragover',init));" : "target.dispatchEvent(new DragEvent('drop',init));source.dispatchEvent(new DragEvent('dragend',init));"}}`);
    await delay(160);
  }
}
async function navigation(requestId) {
  const original=await openRecord(requestId),root=original.ancestors[0],folder=original.ancestors[1],search='.collection-sidebar-tools input[type=search]';
  const previousCopies=(await command('listApiCollectionNodes',[{parentId:root.id,offset:0,limit:50}])).items.filter(node=>node.kind==='http'&&node.name.startsWith(original.node.name+' 副本'));
  for(const copy of previousCopies) {
    await contextAction(copy.id,'删除'); await wait(`!!document.querySelector('[role=alertdialog]')`);
    await evaluate(`[...document.querySelectorAll('[role=alertdialog] button')].find(e=>e.textContent==='删除').click()`);
    await wait(`!document.querySelector('[role=alertdialog]')&&!document.querySelector('.collection-tree-title[data-node-id="${copy.id}"]')`);
  }
  await text(search,'collection-fixture');
  await wait(`!!document.querySelector('.collection-sidebar[data-search=true] .collection-tree-title[data-node-id="${requestId}"]')`);
  assert.ok(await evaluate(`document.querySelector('.collection-search-path').textContent.includes(${literal(folder.name)})`)); pass('URL search returns the request with its ancestor path');
  await text(search,'no-match-unique-fixture'); await wait(`document.querySelector('.collection-sidebar').textContent.includes('没有匹配')`);
  await text(search,''); await wait(`!!document.querySelector('.collection-sidebar[data-search=false] .collection-tree-title[data-node-id="${requestId}"]')`); pass('clearing search restores expanded folders');
  assert.deepEqual(await contextAction(requestId,'打开'),['打开','复制','复制 URL','重命名','删除']);
  await contextAction(requestId,'复制 URL'); await wait(`[...document.querySelectorAll('[data-sonner-toast]')].some(e=>e.textContent.includes('URL 已复制'))`); pass('request menu has all specified actions and copies its URL');
  await text('.collection-url-label input','http://localhost/unsaved-navigation-fixture');
  assert.deepEqual(await contextAction(folder.id,'重命名'),['新建 HTTP','新建 WebSocket','新建文件夹','重命名','删除']);
  await text('.text-entry-dialog input','已重命名目录'); await click('.text-entry-dialog button[type=submit]');
  await wait(`!document.querySelector('.text-entry-dialog')&&document.querySelector('.collection-breadcrumb').textContent.includes('已重命名目录')`);
  assert.equal(await evaluate(`document.querySelector('.collection-url-label input').value`),'http://localhost/unsaved-navigation-fixture'); pass('rename updates open breadcrumbs and preserves drafts');
  await contextAction(requestId,'复制'); await wait(`document.querySelector('.collection-tab[data-selected=true] [role=tab]').textContent.includes('副本')`);
  const copyId=await evaluate(`document.querySelector('.collection-tab[data-selected=true]').dataset.nodeId`),copy=await command('getApiCollectionDefinition',[copyId]);
  assert.notEqual(copyId,requestId); assert.equal(copy.url,original.url); pass('copy opens an independent saved definition');
  await openRecord(copyId); await drag(copyId,root.id,'inside');
  await wait(`!document.querySelector('.collection-breadcrumb').textContent.includes('已重命名目录')`);
  assert.equal((await command('getApiCollectionDefinition',[copyId])).node.parentId,root.id); pass('dragging changes the parent and open breadcrumb');
  await wait(`!!document.querySelector('.collection-tree-title[data-node-id="${copyId}"]')`); await drag(folder.id,copyId,'after');
  const firstIs=id=>`(async()=>{const {commands}=await import('/src/lib/ipc/bindings.ts');const r=await commands.listApiCollectionNodes({parentId:${literal(root.id)},offset:0,limit:50});return r.status==='ok'&&r.data.items[0].id===${literal(id)};})()`;
  await wait(firstIs(copyId)); pass('dragging siblings persists their new order');
  await click(`.collection-tree-title[data-node-id="${copyId}"]`); await evaluate(`document.querySelector('.collection-sidebar [role=tree]').focus()`);
  await cdp('Input.dispatchKeyEvent',{type:'keyDown',key:'ArrowDown',code:'ArrowDown',windowsVirtualKeyCode:40,modifiers:1}); await cdp('Input.dispatchKeyEvent',{type:'keyUp',key:'ArrowDown',code:'ArrowDown',windowsVirtualKeyCode:40});
  await wait(firstIs(folder.id)); pass('Alt+Down reorders without dragging');
  await openRecord(requestId); const preview=await command('previewApiCollectionDeletion',[folder.id]); await contextAction(folder.id,'删除'); await wait(`!!document.querySelector('[role=alertdialog]')`);
  assert.ok(await evaluate(`document.querySelector('[role=alertdialog]').textContent.includes(${literal(`共 ${preview.count} 个节点`)})&&document.querySelector('[role=alertdialog]').textContent.includes('未保存修改')`));
  await evaluate(`[...document.querySelectorAll('[role=alertdialog] button')].find(e=>e.textContent==='取消').click()`); await wait(`!document.querySelector('[role=alertdialog]')`);
  assert.equal(await evaluate(`document.querySelector('.collection-url-label input').value`),'http://localhost/unsaved-navigation-fixture'); pass('deletion confirms descendants and cancellation keeps drafts');
  await contextAction(folder.id,'删除'); await wait(`!!document.querySelector('[role=alertdialog]')`); await evaluate(`[...document.querySelectorAll('[role=alertdialog] button')].find(e=>e.textContent==='删除').click()`);
  await wait(`!document.querySelector('[role=alertdialog]')&&!document.querySelector('.collection-tab[data-node-id="${requestId}"]')`);
  assert.ok(await evaluate(`!!document.querySelector('.collection-tab[data-node-id="${copyId}"]')`)); pass('subtree deletion closes affected tabs and keeps the copy');
  await openRecord(copyId); await text('.collection-url-label input','http://localhost/saved-on-close-fixture'); await click('.collection-tab[data-selected=true] button[aria-label^="关闭 "]'); await wait(`!!document.querySelector('.collection-close-dialog')`);
  await evaluate(`[...document.querySelectorAll('.collection-close-dialog button')].find(e=>e.textContent==='保存并关闭').click()`); await wait(`!document.querySelector('.collection-close-dialog')&&!document.querySelector('.collection-tab[data-node-id="${copyId}"]')`);
  assert.equal((await command('getApiCollectionDefinition',[copyId])).url,'http://localhost/saved-on-close-fixture'); pass('save-and-close persists the draft before closing');
  await openRecord(copyId); console.log(JSON.stringify({passed,failed:0,fixture:{rootId:root.id,requestId:copyId}}));
}
async function configTab(label) {
  await evaluate(`{const e=[...document.querySelectorAll('.collection-config-tabbar [role=tab]')].find(e=>e.textContent.startsWith(${literal(label)}));e.dispatchEvent(new MouseEvent('mousedown',{bubbles:true,cancelable:true,button:0}));}`);
  await wait(`[...document.querySelectorAll('.collection-config-tabbar [role=tab]')].some(e=>e.dataset.state==='active'&&e.textContent.startsWith(${literal(label)}))`);
}
async function choose(selector,label) {
  await click(selector);await wait(`[...document.querySelectorAll('[role=option]')].some(e=>e.textContent===${literal(label)})`);
  await evaluate(`[...document.querySelectorAll('[role=option]')].find(e=>e.textContent===${literal(label)}).click()`);
}
async function saveConfig() {
  await click('.collection-breadcrumb button[aria-label=保存接口配置]');
  await wait(`document.querySelector('.collection-breadcrumb button[aria-label=保存接口配置]').disabled&&!document.querySelector('.collection-tab[data-selected=true] [aria-label=未保存]')`);
}
async function addConfigRow(label,key,value) {
  await configTab(label);
  const index=await evaluate(`[...document.querySelectorAll('.collection-key-values input')].filter(e=>e.getAttribute('aria-label')?.startsWith(${literal(label+'键 ')})).map(e=>Number(e.getAttribute('aria-label').split(' ').at(-1))).at(-1)`);
  await text(`.collection-key-values input[aria-label="${label}键 ${index}"]`,key);
  if (value!==undefined) await text(`.collection-key-values input[aria-label="${label}值 ${index}"]`,value);
  return index;
}
async function enterSecret(value) {
  await wait(`!!document.querySelector('.collection-secret-dialog input[type=password]')`);
  await text('.collection-secret-dialog input[type=password]',value);
  await click('.collection-secret-dialog button[type=submit]');
  await wait(`!document.querySelector('.collection-secret-dialog')`);
}
async function configuration(requestId) {
  const original=await openRecord(requestId),[root,folder,nested]=original.ancestors;
  await openRecord(root.id);await addConfigRow('参数','lang','zh');await addConfigRow('请求头','X-Team','A');
  await configTab('授权');await click('[aria-label="授权类型"]');
  assert.deepEqual(await evaluate(`[...document.querySelectorAll('[role=option]')].map(e=>e.textContent)`),['无','Basic Auth','Bearer Token','API Key']);
  await evaluate(`[...document.querySelectorAll('[role=option]')].find(e=>e.textContent==='Bearer Token').click()`);
  await click('.collection-authorization .collection-secret-value');await enterSecret('native-private-bearer-fixture');await saveConfig();
  const savedRoot=await command('getApiCollectionDefinition',[root.id]);assert.ok(savedRoot.configuration.authorization.hasSecret);assert.ok(!JSON.stringify(savedRoot).includes('native-private-bearer-fixture'));
  pass('collection config saves table rows and a masked Bearer credential through the real controls');
  await openRecord(folder.id);await configTab('授权');await click('[aria-label="授权类型"]');
  assert.deepEqual(await evaluate(`[...document.querySelectorAll('[role=option]')].map(e=>e.textContent)`),['继承','无','Basic Auth','Bearer Token','API Key']);
  await cdp('Input.dispatchKeyEvent',{type:'keyDown',key:'Escape',code:'Escape',windowsVirtualKeyCode:27});await cdp('Input.dispatchKeyEvent',{type:'keyUp',key:'Escape',code:'Escape',windowsVirtualKeyCode:27});
  await addConfigRow('参数','region','cn');await saveConfig();pass('an empty folder always offers inheritance independently of table contents');
  await openRecord(nested.id);await addConfigRow('请求头','x-team','B');await configTab('授权');await choose('[aria-label="授权类型"]','无');await saveConfig();
  await openRecord(requestId);await addConfigRow('参数','lang','en');await addConfigRow('参数','lang','fr');await addConfigRow('参数','region','disabled');await click('[aria-label="启用参数第 3 行"]');await saveConfig();
  let current=await command('getApiCollectionDefinition',[requestId]);let effective=await command('previewApiCollectionConfiguration',[{nodeId:requestId,expectedRevision:current.node.revision,configuration:current.configuration}]);
  assert.deepEqual(effective.parameters.map(row=>[row.key,row.value]),[['region','cn'],['lang','en'],['lang','fr']]);assert.equal(effective.headers[0].value,'B');assert.equal(effective.authorization.kind,'none');
  await click('[aria-label="查看有效配置"]');await wait(`!!document.querySelector('.collection-effective-preview')`);
  assert.ok(await evaluate(`document.querySelector('.collection-effective-preview').textContent.includes(${literal(nested.name)})`));
  pass('three ancestors resolve duplicate parameters, disabled local rows, case-insensitive headers and explicit no-auth');
  await openRecord(nested.id);await configTab('授权');await choose('[aria-label="授权类型"]','继承');await saveConfig();
  await openRecord(requestId);current=await command('getApiCollectionDefinition',[requestId]);effective=await command('previewApiCollectionConfiguration',[{nodeId:requestId,expectedRevision:current.node.revision,configuration:current.configuration}]);
  assert.equal(effective.authorization.kind,'bearer');assert.equal(effective.authorizationSource.nodeId,root.id);assert.ok(effective.authorization.hasSecret);assert.ok(!JSON.stringify(effective).includes('native-private-bearer-fixture'));
  pass('changing a parent is used by the next preview without resaving the request');
  const index=await addConfigRow('请求头','Authorization');await click(`button[aria-label="设置请求头敏感值 ${index}"]`);await enterSecret('native-private-header-fixture');
  await openRecord(root.id);await openRecord(requestId);await configTab('请求头');assert.ok(await evaluate(`document.querySelector('.collection-key-values').textContent.includes('已设置')`));await saveConfig();
  current=await command('getApiCollectionDefinition',[requestId]);assert.ok(current.configuration.headers[0].hasSecret);assert.equal(current.configuration.headers[0].value,'');assert.ok(!JSON.stringify(current).includes('native-private-header-fixture'));
  pass('sensitive header drafts survive tab switches and are returned only as presence flags');
  await addConfigRow('参数','temporary','remove-me');await click('[aria-label="移除参数第 4 行"]');await configTab('请求头');await openRecord(root.id);await openRecord(requestId);
  assert.ok(await evaluate(`document.querySelector('.collection-config-tabbar [role=tab][data-state=active]').textContent.startsWith('请求头')`));
  assert.equal((await command('getApiCollectionDefinition',[requestId])).configuration.parameters.length,3);pass('row removal and per-tab configuration selection preserve the saved definition');
  await openRecord(root.id);await configTab('脚本');await wait(`!!document.querySelector('.collection-script-editor .cm-content')`);
  await evaluate(`document.querySelector('.collection-script-editor .cm-content').focus()`);
  await cdp('Input.dispatchKeyEvent',{type:'keyDown',key:'a',code:'KeyA',windowsVirtualKeyCode:65,modifiers:2});await cdp('Input.dispatchKeyEvent',{type:'keyUp',key:'a',code:'KeyA',windowsVirtualKeyCode:65});
  const code='def before_request(request):\n    return request\n';await cdp('Input.insertText',{text:code});await evaluate(`new Promise(r=>requestAnimationFrame(r))`);await click('.collection-script-toolbar input[type=checkbox]');await saveConfig();
  assert.equal((await command('getApiCollectionDefinition',[root.id])).configuration.script.code,code);await wait(`document.querySelectorAll('.collection-script-editor .cm-content span').length>0`);pass('Python editor highlights, toggles and saves the request hook');
  await openRecord(requestId);current=await command('getApiCollectionDefinition',[requestId]);effective=await command('previewApiCollectionConfiguration',[{nodeId:requestId,expectedRevision:current.node.revision,configuration:current.configuration}]);assert.deepEqual(effective.scripts.map(source=>source.nodeId),[root.id]);
  pass('the enabled ancestor script appears once and in source order');
  console.log(JSON.stringify({passed,failed:0,fixture:{rootId:root.id,requestId}}));
}
async function configurationStates(requestId) {
  await openRecord(requestId);const original=await evaluate(`(async()=>(await import('/src/stores/ui-store.ts')).useUiStore.getState().theme)()`);
  try { for(const theme of ['light','dark','system']) {
    await evaluate(`(async()=>(await import('/src/stores/ui-store.ts')).useUiStore.getState().setTheme(${literal(theme)}))()`);await configTab('参数');
    await evaluate(`document.querySelector('[aria-label="参数键 1"]').focus()`);
    assert.ok(await evaluate(`{const e=document.querySelector('[aria-label="参数键 1"]');e.matches(':focus-visible')&&parseFloat(getComputedStyle(e).outlineWidth)>0;}`));pass(`${theme} table input retains keyboard focus feedback`);
    const colors=await evaluate(`{const root=document.querySelector('.api-collections'),e=root.querySelector('[aria-label="移除参数第 1 行"]'),probe=document.createElement('span');probe.style.background='var(--delete-action-background)';probe.style.color='var(--delete-action-foreground)';probe.style.borderColor='var(--border)';root.append(probe);const result={actualBg:getComputedStyle(e).backgroundColor,expectedBg:getComputedStyle(probe).backgroundColor,actualFg:getComputedStyle(e).color,expectedFg:getComputedStyle(probe).color,actualBorder:getComputedStyle(root.querySelector('.collection-key-values tbody tr[data-row-id]')).borderBottomColor,expectedBorder:getComputedStyle(probe).borderBottomColor};probe.remove();result;}`);
    assert.equal(colors.actualBg,colors.expectedBg);assert.equal(colors.actualFg,colors.expectedFg);assert.equal(colors.actualBorder,colors.expectedBorder);pass(`${theme} table borders and removal use the shared semantic colors`);
    const activeTab='.collection-config-tabbar [role=tab][data-state=active]',disabled='.collection-key-values [data-row-id]:last-child button[aria-label^="移除"]';
    const border=await evaluate(`getComputedStyle(document.querySelector(${literal(activeTab)})).borderBottomColor`);await point(activeTab);await point(activeTab,'mousePressed');await point(activeTab,'mouseReleased');assert.equal(await evaluate(`getComputedStyle(document.querySelector(${literal(activeTab)})).borderBottomColor`),border);
    const surface=await evaluate(`getComputedStyle(document.querySelector(${literal(disabled)})).backgroundColor`);await point(disabled);assert.equal(await evaluate(`getComputedStyle(document.querySelector(${literal(disabled)})).backgroundColor`),surface);pass(`${theme} selected tab and disabled removal retain their states on hover and press`);
    assert.ok(await evaluate(`{const rows=[...document.querySelectorAll('.collection-key-values [data-row-id]')];rows.at(-1).querySelector('input[type=checkbox]').disabled&&rows.at(-1).querySelector('button[aria-label^="移除"]').disabled;}`));
    await configTab('授权');assert.ok(await evaluate(`document.querySelector('.collection-authorization').textContent.includes('继承')`));pass(`${theme} inheritance and disabled trailing-row controls remain available`);
  } } finally { await evaluate(`(async()=>(await import('/src/stores/ui-store.ts')).useUiStore.getState().setTheme(${literal(original)}))()`); }
  const request=await command('getApiCollectionDefinition',[requestId]);const node=await command('createApiCollectionNode',[{id:crypto.randomUUID(),parentId:request.node.collectionId,kind:'http',name:'虚拟化表格验收'}]);let definition=await command('getApiCollectionDefinition',[node.id]);
  const configuration={...definition.configuration,parameters:Array.from({length:256},(_,index)=>({id:crypto.randomUUID(),enabled:true,key:'field'+index,value:'value'+index,secret:false,hasSecret:false,secretDraft:null}))};
  await command('saveApiCollectionDefinition',[{nodeId:node.id,expectedRevision:node.revision,name:node.name,method:definition.method,url:definition.url,configuration}]);
  // Refresh the metadata page by changing a real browse selection before opening the new row.
  await text('.collection-sidebar-tools input[type=search]','虚拟化表格验收');await wait(`!!document.querySelector('.collection-sidebar[data-search=true] .collection-tree-title[data-node-id="${node.id}"]')`);await click(`.collection-tree-title[data-node-id="${node.id}"]`);await wait(`!!document.querySelector('.collection-tab[data-node-id="${node.id}"][data-selected=true]')`);await configTab('参数');
  assert.ok(await evaluate(`document.querySelectorAll('.collection-key-values [data-row-id]').length<30`));
  await evaluate(`{const e=document.querySelector('.collection-key-values .collection-grid-scroll');e.scrollTop=e.scrollHeight;}`);await wait(`!!document.querySelector('[aria-label="参数键 256"]')`);
  await text('[aria-label="参数值 256"]','edited-last-row');await saveConfig();definition=await command('getApiCollectionDefinition',[node.id]);assert.equal(definition.configuration.parameters.length,256);assert.equal(definition.configuration.parameters[255].value,'edited-last-row');pass('256 rows remain virtualized and the final row edits without dropping earlier values');
  await contextAction(node.id,'删除');await wait(`!!document.querySelector('[role=alertdialog]')`);await evaluate(`[...document.querySelectorAll('[role=alertdialog] button')].find(e=>e.textContent==='删除').click()`);await wait(`!document.querySelector('[role=alertdialog]')`);
  await text('.collection-sidebar-tools input[type=search]','');await wait(`document.querySelector('.collection-sidebar').dataset.search==='false'`);await openRecord(requestId);
  console.log(JSON.stringify({passed,failed:0}));
}
async function configurationAuthTypes(requestId) {
  const request=await openRecord(requestId),children=await command('listApiCollectionNodes',[{parentId:request.node.collectionId,offset:0,limit:50}]),node=children.items.find(node=>node.name==='授权类型验收')??await command('createApiCollectionNode',[{id:crypto.randomUUID(),parentId:request.node.collectionId,kind:'http',name:'授权类型验收'}]);
  await text('.collection-sidebar-tools input[type=search]','授权类型验收');await wait(`!!document.querySelector('.collection-sidebar[data-search=true] .collection-tree-title[data-node-id="${node.id}"]')`);await click(`.collection-tree-title[data-node-id="${node.id}"]`);await wait(`!!document.querySelector('.collection-tab[data-node-id="${node.id}"][data-selected=true]')`);await configTab('授权');
  await choose('[aria-label="授权类型"]','Basic Auth');await text('.collection-authorization input','fixture-user');await click('.collection-authorization .collection-secret-value');await enterSecret('native-private-basic-fixture');await saveConfig();
  let definition=await command('getApiCollectionDefinition',[node.id]);assert.equal(definition.configuration.authorization.kind,'basic');assert.equal(definition.configuration.authorization.username,'fixture-user');assert.ok(definition.configuration.authorization.hasSecret);assert.ok(!JSON.stringify(definition).includes('native-private-basic-fixture'));pass('Basic Auth stores its username and returns a masked password');
  await choose('[aria-label="授权类型"]','API Key');await text('.collection-authorization input','X-Fixture-Key');await click('.collection-authorization .collection-secret-value');await enterSecret('native-private-api-key-fixture');await saveConfig();
  definition=await command('getApiCollectionDefinition',[node.id]);assert.equal(definition.configuration.authorization.location,'header');assert.ok(definition.configuration.authorization.hasSecret);await choose('[aria-label="API Key 位置"]','Query');await saveConfig();definition=await command('getApiCollectionDefinition',[node.id]);assert.equal(definition.configuration.authorization.location,'query');assert.ok(!JSON.stringify(definition).includes('native-private-api-key-fixture'));pass('API Key supports Header and Query while keeping the value masked');
  await choose('[aria-label="授权类型"]','无');await saveConfig();definition=await command('getApiCollectionDefinition',[node.id]);assert.equal(definition.configuration.authorization.kind,'none');assert.equal(definition.configuration.authorization.hasSecret,false);
  await choose('[aria-label="授权类型"]','继承');await saveConfig();definition=await command('getApiCollectionDefinition',[node.id]);const effective=await command('previewApiCollectionConfiguration',[{nodeId:node.id,expectedRevision:definition.node.revision,configuration:definition.configuration}]);assert.equal(effective.authorization.kind,'bearer');pass('no-auth clears local credentials and inheritance resumes the parent authorization');
  await contextAction(node.id,'删除');await wait(`!!document.querySelector('[role=alertdialog]')`);await evaluate(`[...document.querySelectorAll('[role=alertdialog] button')].find(e=>e.textContent==='删除').click()`);await wait(`!document.querySelector('[role=alertdialog]')`);await text('.collection-sidebar-tools input[type=search]','');await wait(`document.querySelector('.collection-sidebar').dataset.search==='false'`);await openRecord(requestId);console.log(JSON.stringify({passed,failed:0}));
}
async function httpRequests(requestId) {
  const wire = [], connections = new Set(); let closed = 0;
  const server = createServer((request, response) => {
    assert.ok(wire.length < 128, "fixture request log remains bounded");
    wire.push({ method: request.method, url: request.url, headers: request.headers });
    const path = request.url.split("?")[0];
    if (path === "/stall") return;
    response.statusCode = path === "/404" ? 404 : path === "/500" ? 500 : 200;
    response.setHeader("Connection", "close");
    if (path === "/binary") { response.setHeader("Content-Type", "application/octet-stream"); response.end(Buffer.from([0, 1, 255])); }
    else if (path === "/large") { response.setHeader("Content-Type", "text/plain"); response.end("z".repeat(2 * 1024 * 1024 + 100)); }
    else { response.setHeader("Content-Type", "application/json"); response.end(JSON.stringify(wire.at(-1))); }
  });
  server.on("connect", (request, socket) => { wire.push({ method: request.method, url: request.url, headers: request.headers }); socket.end("HTTP/1.1 200 Connection Established\r\n\r\n"); });
  server.on("connection", connection => { assert.ok(connections.size < 8); connections.add(connection); connection.on("close", () => { connections.delete(connection); closed++; }); });
  await new Promise(resolve => server.listen(0, "127.0.0.1", resolve));
  const url = `http://127.0.0.1:${server.address().port}`;
  async function until(check) { const deadline = Date.now() + 8000; while (!check()) { assert.ok(Date.now() < deadline, "local server reached the expected state"); await delay(30); } }
  async function send(path, status = 200) {
    const count = wire.length;
    await text(".collection-url-label input", `${url}${path}`);
    await click('[aria-label="发送请求"]');
    await until(() => wire.length > count);
    await wait(`document.querySelector('.collection-response-summary strong')?.textContent===${literal(String(status))}&&!!document.querySelector('[aria-label="发送请求"]:not(:disabled)')`);
    await delay(100);
    return wire.at(-1);
  }
  let root;
  try {
    const definition = await openRecord(requestId); root = definition.ancestors[0];
    for (const method of ["GET","POST","PUT","PATCH","DELETE","HEAD","OPTIONS","CONNECT","TRACE"]) {
      await choose('[aria-label="请求方法"]',method);
      const request = await send("/echo"); assert.equal(request.method,method);
      assert.equal(request.url,method === "CONNECT" ? url.slice(7) : "/echo");
      assert.match(await evaluate(`document.querySelector('.collection-response-summary').textContent`),/HTTP\/1\.1/);
      if (method === "CONNECT") await wait(`document.querySelector('.collection-response-tools').textContent.includes('连接已关闭')`);
      pass(`${method} sends from the native editor with the expected wire target`);
    }
    await choose('[aria-label="请求方法"]',"GET");
    await openRecord(root.id); await addConfigRow("参数","lang","zh"); await addConfigRow("请求头","X-Native-Team","root"); await configTab("授权"); await choose('[aria-label="授权类型"]',"Bearer Token"); await click('.collection-authorization .collection-secret-value'); await enterSecret("native-http-private-fixture"); await saveConfig();
    await openRecord(requestId); await addConfigRow("参数","lang","en"); await addConfigRow("参数","lang","fr"); await addConfigRow("参数","empty","");
    const inherited = await send("/echo?region=%E4%B8%AD%E6%96%87&raw=%25#fragment");
    assert.equal(inherited.url,"/echo?region=%E4%B8%AD%E6%96%87&raw=%25&lang=en&lang=fr&empty"); assert.equal(inherited.headers["x-native-team"],"root"); assert.equal(inherited.headers.authorization,"Bearer native-http-private-fixture");
    await wait(`document.querySelector('.collection-response-tools').textContent.includes('已隐藏凭据')&&document.querySelector('.collection-response-content .cm-content')?.textContent.includes('<redacted>')`);
    assert.ok(!await evaluate(`document.querySelector('.collection-http-response').textContent.includes('native-http-private-fixture')`)); pass("real inherited query, header and Bearer values reach the server while response credentials stay masked");
    for (const status of [404,500]) { await send(`/${status}`,status); pass(`HTTP ${status} is displayed as a received response`); }
    await send("/binary"); await wait(`document.querySelector('.collection-response-content .cm-content')?.textContent.includes('0001FF')`); pass("binary response uses the Hex preview");
    await send("/large"); await wait(`document.querySelector('.collection-response-tools').textContent.includes('预览已截断')`); pass("large response shows an explicit bounded preview");
    await send("/echo");
    await evaluate(`[...document.querySelectorAll('[aria-label="HTTP 响应数据"] [role=tab]')].find(e=>e.textContent.startsWith('响应头')).dispatchEvent(new MouseEvent('mousedown',{bubbles:true,button:0}))`);
    await wait(`document.querySelector('.collection-response-content').textContent.includes('content-type')&&document.querySelector('.collection-response-content').textContent.includes('application/json')`);
    await evaluate(`[...document.querySelectorAll('[aria-label="HTTP 响应数据"] [role=tab]')].find(e=>e.textContent==='原始').dispatchEvent(new MouseEvent('mousedown',{bubbles:true,button:0}))`);
    await wait(`document.querySelector('.collection-response-content .cm-content')?.textContent.startsWith('HTTP/1.1 200')`);pass('response headers and reconstructed raw view show the received data');
    await evaluate(`{window.__collectionClipboardWrite=navigator.clipboard.writeText.bind(navigator.clipboard);navigator.clipboard.writeText=async value=>{window.__collectionCopiedResponse=value;return window.__collectionClipboardWrite(value);};}`);
    try { await click('[aria-label="复制响应内容"]');await wait(`document.querySelector('.collection-copy').dataset.copyState!=='idle'`);assert.ok(await evaluate(`window.__collectionCopiedResponse.includes('<redacted>')&&!window.__collectionCopiedResponse.includes('native-http-private-fixture')`));pass('response copy passes only the masked displayed text to the clipboard API'); }
    finally { await evaluate(`{navigator.clipboard.writeText=window.__collectionClipboardWrite;delete window.__collectionClipboardWrite;delete window.__collectionCopiedResponse;}`); }
    await evaluate(`[...document.querySelectorAll('[aria-label="HTTP 响应数据"] [role=tab]')].find(e=>e.textContent==='响应体').dispatchEvent(new MouseEvent('mousedown',{bubbles:true,button:0}))`);
    const theme = await evaluate(`(async()=>(await import('/src/stores/ui-store.ts')).useUiStore.getState().theme)()`);
    try {
      for (const value of ["light","dark","system"]) {
        await evaluate(`(async()=>(await import('/src/stores/ui-store.ts')).useUiStore.getState().setTheme(${literal(value)}))()`); await delay(120);
        const button = '.collection-response-tools button[data-state=on]', before = await evaluate(`getComputedStyle(document.querySelector(${literal(button)})).backgroundColor`); await point(button); await point(button,"mousePressed"); assert.equal(await evaluate(`getComputedStyle(document.querySelector(${literal(button)})).backgroundColor`),before); await point(button,"mouseReleased");
        await evaluate(`[...document.querySelectorAll('.collection-response-tools button')].find(e=>e.textContent==="JSON").click()`); await wait(`!!document.querySelector('.collection-response-content .cm-content')`);
        await evaluate(`[...document.querySelectorAll('.collection-response-tools button')].find(e=>e.textContent==="Tree").click()`); await wait(`!!document.querySelector('.collection-response-tree [role=tree]')||!!document.querySelector('.collection-response-tree.ant-tree')`);
        await evaluate(`[...document.querySelectorAll('.collection-response-tools button')].find(e=>e.textContent==="Text").click()`);
        assert.ok(await evaluate(`document.querySelector('.collection-http-panels').getBoundingClientRect().height>100&&document.querySelectorAll('.api-collections [data-slot=resizable-panel]').length===2`));
        assert.ok(await evaluate(`{const copy=document.querySelector('.collection-copy').getBoundingClientRect(),bar=document.querySelector('.collection-response-tabs .collection-config-tabbar').getBoundingClientRect(),line=document.querySelector('.collection-response-content .cm-activeLine');copy.right<=bar.right&&(!line||getComputedStyle(line).backgroundColor!=='rgb(246, 248, 250)')}`));
        if (process.argv[4]) { const picture = await cdp("Page.captureScreenshot",{format:"png"}); writeFileSync(`${process.argv[4]}-${value}.png`,Buffer.from(picture.data,"base64")); }
        pass(`${value} response modes, selected hover/active and split layout are usable`);
      }
    } finally { await evaluate(`(async()=>(await import('/src/stores/ui-store.ts')).useUiStore.getState().setTheme(${literal(theme)}))()`); }
    const rejectedCount=wire.length,invalidUrl='http://user:pass@127.0.0.1/';await text('.collection-url-label input',invalidUrl);await click('[aria-label="发送请求"]');await wait(`document.querySelector('[data-sonner-toast][data-type=error]')?.textContent.includes('有效的接口地址')`);assert.equal(await evaluate(`document.querySelector('.collection-url-label input').value`),invalidUrl);assert.equal(wire.length,rejectedCount);pass('invalid URL gives an error toast and keeps the unsaved input without network traffic');
    await text('.collection-url-label input',`${url}/stall`); await saveConfig();
    let count = wire.length, previousClosed = closed;
    await evaluate(`{const form=document.querySelector('.collection-http-address');form.requestSubmit();form.requestSubmit();}`); await until(()=>wire.length>count); await wait(`!!document.querySelector('[aria-label="取消请求"]:not(:disabled)')`); await delay(160); assert.equal(wire.length,count+1);
    await click('[aria-label="取消请求"]'); await wait(`document.querySelector('.collection-response-summary strong')?.textContent==='已取消'`); await until(()=>closed>previousClosed); pass("double submit sends once and cancellation releases the server connection");
    count=wire.length; await click('[aria-label="发送请求"]'); await until(()=>wire.length>count); await wait(`!!document.querySelector('[aria-label="取消请求"]:not(:disabled)')`);
    await openRecord(root.id); await openRecord(requestId); assert.ok(await evaluate(`!!document.querySelector('[aria-label="取消请求"]')`)); pass("switching collection tabs preserves the in-flight request");
    previousClosed=closed; await click('.collection-tab[data-selected=true] button[aria-label^="关闭 "]'); await wait(`!document.querySelector('.collection-tab[data-node-id="${requestId}"]')`); await until(()=>closed>previousClosed); await openRecord(requestId); await wait(`document.querySelector('.collection-response-summary').textContent==='请求尚未开始'`); pass("closing a clean running tab waits for release and reopening starts with no cached response");
    count=wire.length; await click('[aria-label="发送请求"]'); await until(()=>wire.length>count); await wait(`!!document.querySelector('[aria-label="取消请求"]:not(:disabled)')`); previousClosed=closed;
    await contextAction(root.id,"删除"); await wait(`!!document.querySelector('[role=alertdialog]')`); await evaluate(`[...document.querySelectorAll('[role=alertdialog] button')].find(e=>e.textContent==='删除').click()`); await wait(`!document.querySelector('[role=alertdialog]')&&!document.querySelector('.collection-tab[data-node-id="${requestId}"]')`); await until(()=>closed>previousClosed); pass("deleting a parent stops descendant requests before committing the directory deletion");
    console.log(JSON.stringify({passed,failed:0,deletedRoot:root.id,fixturePort:server.address().port}));
  } finally {
    for (const connection of connections) connection.destroy();
    await new Promise(resolve=>server.close(resolve));
  }
}

async function nativeFileDialog(action,path='',title='选择请求体文件') {
  const folder=process.argv[4], applicationPid=Number(process.argv[5]);
  assert.ok(folder&&/api-collections-p(?:5|7|9|11|12|13)-/.test(folder)&&applicationPid>0);
  await new Promise((resolve,reject)=>{
    const child=spawn('powershell.exe',['-NoProfile','-ExecutionPolicy','Bypass','-File',join(folder,'file-dialog.ps1'),'-ApplicationPid',String(applicationPid),'-Action',action,'-DialogTitle',title,...(path?['-SelectedPath',path]:[])],{windowsHide:true});
    let output='';const timeout=setTimeout(()=>{child.kill();reject(new Error('Owned file-dialog fixture timed out'));},25000);
    child.stdout.on('data',chunk=>output+=chunk);child.stderr.on('data',chunk=>output+=chunk);
    child.on('error',error=>{clearTimeout(timeout);reject(error);});child.on('exit',code=>{clearTimeout(timeout);if(code===0)resolve();else reject(new Error(output));});
  });
}

async function largeUpload(requestId) {
  const folder=process.argv[4], path=join(folder,'large-body.bin'), size=64*1024*1024;
  const fd=openSync(path,'w');try{writeSync(fd,Buffer.from('prefix'));ftruncateSync(fd,size);}finally{closeSync(fd);}
  let received, stalled, released=false;const connections=new Set();
  const server=createServer((request,response)=>{
    if(request.url==='/stall'){stalled=request;request.pause();request.on('error',()=>{});request.on('aborted',()=>{released=true;response.destroy();});return;}
    let total=0;const hash=createHash('sha256');request.on('data',chunk=>{total+=chunk.length;assert.ok(total<=size);hash.update(chunk);});request.on('end',()=>{received={total,hash:hash.digest('hex'),length:Number(request.headers['content-length'])};response.setHeader('Connection','close');response.end('ok');});
  });
  server.on('connection',connection=>{connections.add(connection);connection.on('close',()=>connections.delete(connection));});
  await new Promise(resolve=>server.listen(0,'127.0.0.1',resolve));const url=`http://127.0.0.1:${server.address().port}`;
  const until=async check=>{const deadline=Date.now()+15000;while(!check()){assert.ok(Date.now()<deadline,'native upload reaches expected lifecycle');await delay(50);}};
  try{
    await cdp('Input.dispatchKeyEvent',{type:'keyDown',key:'Escape',code:'Escape',windowsVirtualKeyCode:27});await cdp('Input.dispatchKeyEvent',{type:'keyUp',key:'Escape',code:'Escape',windowsVirtualKeyCode:27});
    await openRecord(requestId);await configTab('请求体');await choose('[aria-label="请求体类型"]','文件');await click('.collection-body-file .button');await nativeFileDialog('select',path);await wait(`document.querySelector('.collection-body-file')?.textContent.includes('large-body.bin')&&!document.querySelector('.collection-body-file .button')?.disabled`);
    await text('.collection-url-label input',url+'/upload');await saveConfig();await click('[aria-label="发送请求"]');await until(()=>received);await wait(`document.querySelector('.collection-response-summary strong')?.textContent==='200'&&!!document.querySelector('[aria-label="发送请求"]:not(:disabled)')`);
    const hash=createHash('sha256');hash.update('prefix');const zeros=Buffer.alloc(65536);let left=size-6;while(left){const count=Math.min(left,zeros.length);hash.update(zeros.subarray(0,count));left-=count;}
    assert.deepEqual(received,{total:size,length:size,hash:hash.digest('hex')});pass('native 64 MiB upload streams exact bytes and the derived Content-Length');
    await text('.collection-url-label input',url+'/stall');await saveConfig();await click('[aria-label="发送请求"]');await until(()=>stalled);await wait(`!!document.querySelector('[aria-label="取消请求"]:not(:disabled)')`);
    await click('.collection-tab[data-selected=true] button[aria-label^="关闭 "]');await wait(`!document.querySelector('.collection-tab[data-node-id="${requestId}"]')`);writeFileSync(path,Buffer.from('released'));stalled.resume();await until(()=>released||connections.size===0);pass('closing a native backpressured upload waits until the file is writable and its socket closes');
    await openRecord(requestId);await configTab('请求体');await choose('[aria-label="请求体类型"]','JSON');await saveConfig();console.log(JSON.stringify({passed,failed:0,requestId,fixturePort:server.address().port}));
  }finally{for(const connection of connections)connection.destroy();await new Promise(resolve=>server.close(resolve));}
}

async function bodyRequests(requestId) {
  const folder=process.argv[4], applicationPid=Number(process.argv[5]);
  assert.ok(folder?.includes('api-collections-p5-')&&applicationPid>0);
  const requests=[], connections=new Set();
  const server=createServer((request,response)=>{
    let size=0, chunks=[], hash=createHash('sha256');
    request.on('data',chunk=>{size+=chunk.length;assert.ok(size<=64*1024*1024);hash.update(chunk);if(size<=128*1024)chunks.push(chunk);});
    request.on('end',()=>{requests.push({method:request.method,url:request.url,headers:request.headers,rawHeaders:request.rawHeaders,body:Buffer.concat(chunks),size,hash:hash.digest('hex')});response.setHeader('Connection','close');response.end('ok');});
  });
  server.on('connection',connection=>{assert.ok(connections.size<8);connections.add(connection);connection.on('close',()=>connections.delete(connection));});
  await new Promise(resolve=>server.listen(0,'127.0.0.1',resolve));
  const url=`http://127.0.0.1:${server.address().port}`;
  const until=async check=>{const deadline=Date.now()+10000;while(!check()){assert.ok(Date.now()<deadline,'fixture received expected body');await delay(40);}};
  async function send(){const count=requests.length;await click('[aria-label="发送请求"]');await until(()=>requests.length===count+1);await wait(`document.querySelector('.collection-response-summary strong')?.textContent==='200'&&!!document.querySelector('[aria-label="发送请求"]:not(:disabled)')`);return requests.at(-1);}
  async function code(value){const selector='.collection-body-editor .cm-content';await wait(`!!document.querySelector(${literal(selector)})`);await evaluate(`document.querySelector(${literal(selector)}).focus()`);await cdp('Input.dispatchKeyEvent',{type:'keyDown',key:'a',code:'KeyA',windowsVirtualKeyCode:65,modifiers:2});await cdp('Input.dispatchKeyEvent',{type:'keyUp',key:'a',code:'KeyA',windowsVirtualKeyCode:65,modifiers:2});await cdp('Input.insertText',{text:value});await delay(100);}
  const dialog=(action,path='')=>nativeFileDialog(action,path);
  try {
    await openRecord(requestId);await choose('[aria-label="请求方法"]','POST');await text('.collection-url-label input',url);await configTab('请求头');await click('[aria-label="显示默认请求头"]');for(const name of ['User-Agent','Connection','Accept','Accept-Encoding','request-Id']){const selector=`[aria-label="启用默认 ${name}"]`;if(!await evaluate(`document.querySelector(${literal(selector)}).checked`))await click(selector);}await configTab('请求体');
    await choose('[aria-label="请求体类型"]','无');assert.ok(!await evaluate(`!!document.querySelector('.collection-body-editor')`));assert.equal((await send()).size,0);pass('none sends an empty body without creating a content editor');
    for(const [kind,value,type] of [['JSON','{"汉字":"值"}','application/json'],['text','中文\nnext','text/plain'],['raw','raw %26 + 文本',undefined],['XML','<root>中文&amp;</root>','application/xml']]){
      await choose('[aria-label="请求体类型"]',kind);await code(value);const wire=await send();assert.deepEqual(wire.body,Buffer.from(value));assert.equal(Number(wire.headers['content-length']),Buffer.byteLength(value));if(type)assert.ok(wire.headers['content-type'].startsWith(type));pass(`${kind} preserves actual UTF-8 body bytes and length`);
    }
    await choose('[aria-label="请求体类型"]','JSON');await wait(`document.querySelector('.collection-body-editor .cm-content')?.textContent.includes('汉字')`);pass('switching body types preserves each independent text draft');
    await code('{invalid');const count=requests.length;await click('[aria-label="发送请求"]');await wait(`document.querySelector('[data-sonner-toast][data-type=error]')?.textContent.includes('JSON')`);assert.equal(requests.length,count);assert.ok(await evaluate(`document.querySelector('.collection-body-editor .cm-content').textContent.includes('invalid')`));pass('invalid JSON reports an error without sending or replacing its draft');
    await code('{"fixed":true}');await code('中'.repeat(700000));assert.ok(await evaluate(`document.querySelector('.collection-body-editor .cm-content').textContent.includes('fixed')`));pass('oversized UTF-8 edits are rejected before changing the tracked editor draft');await choose('[aria-label="请求体类型"]','form-data');
    await text('[aria-label="表单键 1"]','name');await text('[aria-label="表单值 1"]','中文');await text('[aria-label="表单键 2"]','name');await text('[aria-label="表单值 2"]','second');
    const multipart=await send(),boundary=multipart.headers['content-type'].split('boundary=')[1];assert.ok(multipart.body.toString().startsWith(`--${boundary}\r\n`));assert.ok(multipart.body.toString().endsWith(`--${boundary}--\r\n`));assert.equal(multipart.body.toString().match(/name="name"/g).length,2);assert.equal(multipart.rawHeaders.filter((_,i)=>i%2===0&&multipart.rawHeaders[i].toLowerCase()==='content-type').length,1);assert.equal(Number(multipart.headers['content-length']),multipart.size);pass('form-data sends duplicate fields, one matching boundary and the actual byte length');
    await configTab('请求头');assert.ok(!await evaluate(`!!document.querySelector('table[aria-label="默认请求头"]')`));await click('[aria-label="显示默认请求头"]');assert.equal(await evaluate(`document.querySelectorAll('table[aria-label="默认请求头"] tbody tr').length`),8);assert.ok(await evaluate(`document.querySelector('[aria-label="启用默认 Host"]').disabled&&document.querySelector('[aria-label="启用默认 Content-Length"]').disabled`));pass('eight defaults start hidden and derived fields remain locked');
    await text('[aria-label="默认 User-Agent"]','Native-Body-Fixture');await configTab('请求体');const shown=await send();await configTab('请求头');await click('[aria-label="显示默认请求头"]');await click('[aria-label="隐藏默认请求头"]');const hidden=await send();assert.equal(shown.headers['user-agent'],'Native-Body-Fixture');assert.equal(hidden.headers['user-agent'],shown.headers['user-agent']);assert.equal(hidden.headers['content-type'].split(';')[0],shown.headers['content-type'].split(';')[0]);pass('default header visibility does not alter the generated request');
    await click('[aria-label="显示默认请求头"]');await click('[aria-label="启用默认 Accept-Encoding"]');await click('[aria-label="启用默认 request-Id"]');await click('[aria-label="启用默认 User-Agent"]');await click('[aria-label="启用默认 Accept"]');await click('[aria-label="启用默认 Connection"]');const disabled=await send();for(const key of ['accept-encoding','request-id','user-agent','accept','connection'])assert.equal(disabled.headers[key],undefined);pass('disabled optional defaults stay absent on the real connection');
    await configTab('请求体');await choose('[aria-label="请求体类型"]','文件');
    const fixturePath=join(folder,'body-fixture.bin'), fixtureBytes=Buffer.from([0,1,2,255,128,17]);writeFileSync(fixturePath,fixtureBytes);
    await click('.collection-body-file .button');await dialog('select',fixturePath);await wait(`document.querySelector('.collection-body-file').textContent.includes('body-fixture.bin')`);let fileWire=await send();assert.deepEqual(fileWire.body,fixtureBytes);assert.equal(fileWire.headers['content-type'],'application/octet-stream');pass('the real Windows file chooser grants a binary stream with exact bytes');
    await saveConfig();const saved=await command('getApiCollectionDefinition',[requestId]);assert.equal(saved.http.body.file.name,'body-fixture.bin');assert.ok(!JSON.stringify(saved).includes(fixturePath));assert.ok(!JSON.stringify(saved).includes('identity'));pass('saved file definition exposes an opaque selection and no filesystem path');
    await click('.collection-body-file .button');await dialog('cancel');await wait(`!document.querySelector('.collection-body-file .button').disabled`);assert.ok(await evaluate(`document.querySelector('.collection-body-file').textContent.includes('body-fixture.bin')`));pass('cancelling the native chooser preserves the existing selection');
    await click('.collection-body-file .button');await dialog('inspect');await click('.collection-tab[data-selected=true] button[aria-label^="关闭 "]');await wait(`!document.querySelector('.collection-tab[data-node-id="${requestId}"]')`);await openRecord(requestId);await configTab('请求体');pass('closing the tab dismisses its native dialog and waits before reopening');
    fileWire=await send();assert.deepEqual(fileWire.body,fixtureBytes);pass('a reopened saved file retains its node-bound selection');
    writeFileSync(fixturePath,Buffer.from('changed'));const before=requests.length;await click('[aria-label="发送请求"]');await wait(`document.querySelector('[data-sonner-toast][data-type=error]')?.textContent.includes('变化')`);assert.equal(requests.length,before);pass('changed file identity fails before any upload');
    const theme=await evaluate(`(async()=>(await import('/src/stores/ui-store.ts')).useUiStore.getState().theme)()`);
    try{for(const value of ['light','dark','system']){await evaluate(`(async()=>(await import('/src/stores/ui-store.ts')).useUiStore.getState().setTheme(${literal(value)}))()`);await configTab('请求头');await click('[aria-label="显示默认请求头"]');await delay(100);assert.ok(await evaluate(`document.querySelector('table[aria-label="默认请求头"]').getBoundingClientRect().width<=document.querySelector('.collection-http-request').getBoundingClientRect().width`));await click('[aria-label="隐藏默认请求头"]');await configTab('请求体');await choose('[aria-label="请求体类型"]','JSON');await wait(`!!document.querySelector('.collection-body-editor .cm-content')`);const picture=await cdp('Page.captureScreenshot',{format:'png'});writeFileSync(join(folder,`body-${value}.png`),Buffer.from(picture.data,'base64'));pass(`${value} body editor and default-header table stay within their panel`);}}
    finally{await evaluate(`(async()=>(await import('/src/stores/ui-store.ts')).useUiStore.getState().setTheme(${literal(theme)}))()`);}
    await saveConfig();console.log(JSON.stringify({passed,failed:0,fixturePort:server.address().port,requestId}));
  } finally { for(const connection of connections)connection.destroy();await new Promise(resolve=>server.close(resolve)); }
}

async function settingsRequests(requestId, restoring=false) {
  const folder=process.argv[4]; assert.ok(folder?.includes('api-collections-p6-'));
  const wire=[],connections=new Set();
  const respond=(request,response)=>{assert.ok(wire.length<64);wire.push({url:request.url,headers:request.headers});response.setHeader('Connection','close');if(request.url.startsWith('/set-cookie'))response.setHeader('Set-Cookie','session=native-private-cookie; Path=/; HttpOnly');response.setHeader('Content-Type','application/json');response.end(JSON.stringify({wire:wire.at(-1),cookie:request.url.startsWith('/set-cookie')?'native-private-cookie':undefined}));};
  const server=createServer(respond),tls=createHttpsServer({key:readFileSync(join(folder,'fixture-key.pem')),cert:readFileSync(join(folder,'fixture-cert.pem'))},respond);
  for(const service of [server,tls])service.on('connection',connection=>{assert.ok(connections.size<8);connections.add(connection);connection.on('close',()=>connections.delete(connection));});
  await new Promise(resolve=>server.listen(0,'127.0.0.1',resolve));await new Promise(resolve=>tls.listen(0,'127.0.0.1',resolve));
  const url=`http://127.0.0.1:${server.address().port}`,secure=`https://127.0.0.1:${tls.address().port}`;
  const until=async check=>{const end=Date.now()+10000;while(!check()){assert.ok(Date.now()<end);await delay(40);}};
  async function toggle(label,value){const selector=`.collection-http-settings input[aria-label="${label}"]`;await configTab('设置');if(await evaluate(`document.querySelector(${literal(selector)}).checked`)!==value)await click(selector);}
  async function send(path){const count=wire.length;await text('.collection-url-label input',path);await click('[aria-label="发送请求"]');await until(()=>wire.length===count+1);await wait(`document.querySelector('.collection-response-summary strong')?.textContent==='200'&&!!document.querySelector('[aria-label="发送请求"]:not(:disabled)')`);await delay(80);return wire.at(-1);}
  const flags=['自动保存','使用 Cookie','request ID','SSL 证书校验','参数省略等号','URL 输入提示'];
  try {
    const definition=await openRecord(requestId);const cid=definition.node.collectionId;
    if(restoring){assert.ok(Object.entries(definition.http.settings).filter(([key])=>key!=='protocol').every(([,value])=>value===false));pass('restart restores all six disabled request settings');await toggle('使用 Cookie',true);const request=await send(url+'/restore-cookie');assert.equal(request.headers.cookie,'session=native-private-cookie');pass('the protected session Cookie survives a real application restart');await saveConfig();console.log(JSON.stringify({passed,failed:0}));return;}
    await configTab('设置');assert.equal(await evaluate(`document.querySelectorAll('.collection-http-settings input[type=checkbox]:checked').length`),6);pass('all six settings are enabled on a new HTTP interface');
    await command('clearApiCollectionCookies',[cid]);await send(url+'/set-cookie');await send(url+'/echo');assert.equal(wire.at(-1).headers.cookie,'session=native-private-cookie');assert.ok(!await evaluate(`document.querySelector('.collection-http-response').textContent.includes('native-private-cookie')`));pass('automatic Cookie receive/send works and response previews hide its value');
    const history=await command('listApiCollectionHistory',[{collectionId:cid,offset:0,limit:25}]);assert.equal(history.total,2);const detail=await command('getApiCollectionHistory',[cid,history.items[0].id]);assert.ok(!JSON.stringify(detail).includes('native-private-cookie'));pass('persistent terminal history hides Cookie values in request and response details');
    await click('[aria-label="集合请求历史"]');await wait(`document.querySelectorAll('table[aria-label="集合请求历史"] tbody tr').length===2`);await click('.collection-history-open');await wait(`!!document.querySelector('.collection-history-detail .cm-content')`);await click('[aria-label="关闭历史"]');pass('the history dialog pages metadata and opens its real protected detail');
    for(const label of flags)await toggle(label,false);await saveConfig();const before=(await command('listApiCollectionHistory',[{collectionId:cid,offset:0,limit:25}])).total;
    await evaluate(`window.__collectionClipboardReads=0;window.__collectionClipboardOriginal=navigator.clipboard.readText;Object.defineProperty(navigator.clipboard,'readText',{configurable:true,value:async()=>{window.__collectionClipboardReads++;return 'http://127.0.0.1/clipboard-fixture';}})`);
    const disabled=await send(url+'/empty?empty=');assert.equal(disabled.url,'/empty?empty=');assert.equal(disabled.headers['request-id'],undefined);assert.equal(disabled.headers.cookie,undefined);assert.equal((await command('listApiCollectionHistory',[{collectionId:cid,offset:0,limit:25}])).total,before);assert.equal(await evaluate('window.__collectionClipboardReads'),0);pass('disabled history, Cookie, request ID, empty-value and URL-hint settings affect real behavior');
    await command('clearApiCollectionCookies',[cid]);await send(url+'/set-cookie');await toggle('使用 Cookie',true);assert.equal((await send(url+'/off-no-write')).headers.cookie,undefined);pass('Cookie disabled suppresses both reads and Set-Cookie persistence');
    await send(url+'/set-cookie');await toggle('自动保存',true);await toggle('URL 输入提示',true);await text('.collection-url-label input',url+'/safe-history');await click('[aria-label="发送请求"]');await wait(`document.querySelector('.collection-response-summary strong')?.textContent==='200'&&!!document.querySelector('[aria-label="发送请求"]:not(:disabled)')`);await delay(150);await text('.collection-url-label input','http://127.0.0.1/clip');await wait(`document.querySelector('.collection-url-suggestions')?.textContent.includes('clipboard-fixture')`);assert.ok(await evaluate('window.__collectionClipboardReads')>0);await click('.collection-url-suggestions button');assert.equal(await evaluate(`document.querySelector('.collection-url-label input').value`),'http://127.0.0.1/clipboard-fixture');pass('enabled URL suggestions read once on focus and insert the selected clipboard URL');
    const suggestions=await command('listApiCollectionUrlSuggestions',[cid,url+'/safe']);assert.ok(suggestions.some(item=>item.url===url+'/safe-history'));pass('URL suggestions include bounded safe request history');
    await toggle('SSL 证书校验',true);await text('.collection-url-label input',secure+'/untrusted');await click('[aria-label="发送请求"]');await wait(`document.querySelector('.collection-http-response')?.textContent.includes('TLS')&&!!document.querySelector('[aria-label="发送请求"]:not(:disabled)')`);pass('default certificate verification rejects the isolated untrusted/mismatched certificate');
    await toggle('SSL 证书校验',false);await send(secure+'/allowed');pass('disabling SSL verification permits only this request to use the fixture certificate');
    await toggle('SSL 证书校验',true);await text('.collection-url-label input',secure+'/strict-again');await click('[aria-label="发送请求"]');await wait(`document.querySelector('.collection-http-response')?.textContent.includes('TLS')&&!!document.querySelector('[aria-label="发送请求"]:not(:disabled)')`);pass('re-enabling SSL verification rejects the same endpoint again');
    const theme=await evaluate(`(async()=>(await import('/src/stores/ui-store.ts')).useUiStore.getState().theme)()`);
    try{for(const value of ['light','dark','system']){await evaluate(`(async()=>(await import('/src/stores/ui-store.ts')).useUiStore.getState().setTheme(${literal(value)}))()`);await configTab('设置');await delay(100);assert.ok(await evaluate(`{const panel=document.querySelector('.collection-http-settings'),box=panel.getBoundingClientRect();panel.scrollWidth<=box.width+1}`));const shot=await cdp('Page.captureScreenshot',{format:'png'});writeFileSync(join(folder,`settings-${value}.png`),Buffer.from(shot.data,'base64'));pass(`${value} request settings preserve layout and semantic surfaces`);}}
    finally{await evaluate(`(async()=>(await import('/src/stores/ui-store.ts')).useUiStore.getState().setTheme(${literal(theme)}))()`);}
    for(const label of flags)await toggle(label,false);await saveConfig();console.log(JSON.stringify({passed,failed:0,requestId,collectionId:cid,ports:[server.address().port,tls.address().port]}));
  } finally {await evaluate(`if(window.__collectionClipboardOriginal)Object.defineProperty(navigator.clipboard,'readText',{configurable:true,value:window.__collectionClipboardOriginal})`).catch(()=>undefined);for(const connection of connections)connection.destroy();await Promise.all([server,tls].map(service=>new Promise(resolve=>service.close(resolve))));}
}

async function protocolRequests(requestId) {
  const folder=process.argv[4];assert.ok(folder?.includes('api-collections-p7-'));
  const child=spawn(join(folder,'protocol-fixture.exe'),[folder],{windowsHide:true,stdio:['pipe','pipe','pipe']});
  let buffer='',metadata,stderr='';const wire=[];
  const ready=new Promise((resolve,reject)=>{child.on('error',reject);child.stdout.on('data',chunk=>{buffer+=chunk;assert.ok(buffer.length<1024*1024);for(;;){const index=buffer.indexOf('\n');if(index<0)break;const value=JSON.parse(buffer.slice(0,index));buffer=buffer.slice(index+1);if(value.http3Port){metadata=value;resolve(value);}else if(value.wire){assert.ok(wire.length<96);wire.push(value.wire);}}});child.stderr.on('data',chunk=>{stderr=(stderr+chunk).slice(-8192);});child.on('exit',code=>{if(!metadata)reject(new Error(`Protocol fixture exited ${code}: ${stderr}`));});});
  const until=async check=>{const deadline=Date.now()+30000;while(!check()){assert.ok(Date.now()<deadline,'native protocol fixture reached its expected state');await delay(40);}};
  const connections=new Set(),listeners=[];
  let ports;
  async function toggleSsl(value){await configTab('设置');const selector='[aria-label="SSL 证书校验"]';if(await evaluate(`document.querySelector(${literal(selector)}).checked`)!==value)await click(selector);}
  async function send(url){const count=wire.length;await text('.collection-url-label input',url);await click('[aria-label="发送请求"]');await until(()=>wire.length===count+1);await wait(`document.querySelector('.collection-response-summary strong')?.textContent==='200'&&!!document.querySelector('[aria-label="发送请求"]:not(:disabled)')`);return wire.at(-1);}
  try {
    ports=await Promise.race([ready,delay(10000).then(()=>{throw new Error('Protocol fixture did not start');})]);
    await openRecord(requestId);await delay(100);if(await evaluate(`[...document.querySelectorAll('.api-collections button')].some(e=>e.textContent.trim()==='重新连接')`)){await evaluate(`[...document.querySelectorAll('.api-collections button')].find(e=>e.textContent.trim()==='重新连接').click()`);await wait(`!!document.querySelector('[aria-label="发送请求"]:not(:disabled)')`);}await configTab('请求体');await choose('[aria-label="请求体类型"]','无');await choose('[aria-label="请求方法"]','GET');await toggleSsl(false);
    for(const [label,scheme,port,expected] of [['自动','http',ports.httpPort,'HTTP/1.1'],['HTTP/1.1','http',ports.httpPort,'HTTP/1.1'],['HTTP/2','http',ports.http2Port,'HTTP/2.0'],['自动','https',ports.httpsPort,'HTTP/2.0'],['HTTP/1.1','https',ports.httpsPort,'HTTP/1.1'],['HTTP/2','https',ports.httpsPort,'HTTP/2.0'],['HTTP/3','https',ports.http3Port,'HTTP/3.0']]){
      await configTab('设置');await choose('[aria-label="协议"]',label);const actual=await send(`${scheme}://127.0.0.1:${port}/echo`);assert.equal(actual.protocol,expected);assert.ok(await evaluate(`document.querySelector('.collection-response-summary').textContent.includes(${literal(expected)})`));pass(`${label} ${scheme} uses the real ${expected} transport in the Windows app`);
    }
    await configTab('设置');await choose('[aria-label="协议"]','HTTP/2');const before=wire.length;await text('.collection-url-label input',`http://127.0.0.1:${ports.httpPort}/no-fallback`);await click('[aria-label="发送请求"]');await wait(`document.querySelector('.collection-http-response').textContent.includes('HTTP/2 请求或响应失败')&&!!document.querySelector('[aria-label="发送请求"]:not(:disabled)')`);assert.equal(wire.length,before);pass('an explicit HTTP/2 request fails against an HTTP/1 server without sending a downgraded request');
    await configTab('设置');await choose('[aria-label="协议"]','HTTP/3');await text('.collection-url-label input',`http://127.0.0.1:${ports.httpPort}/no-quic`);await click('[aria-label="发送请求"]');await wait(`document.querySelector('.collection-http-response').textContent.includes('HTTP/3 需要 HTTPS')&&!!document.querySelector('[aria-label="发送请求"]:not(:disabled)')`);pass('HTTP/3 rejects a cleartext HTTP target before network send');
    for(const [label,port,expected] of [['HTTP/2',ports.httpsPort,'HTTP/2.0'],['HTTP/3',ports.http3Port,'HTTP/3.0']]){
      await configTab('设置');await choose('[aria-label="协议"]',label);await choose('[aria-label="请求方法"]','POST');await configTab('请求体');await choose('[aria-label="请求体类型"]','text');const body='协议正文\nUTF-8';await wait(`!!document.querySelector('.collection-body-editor .cm-content')`);await evaluate(`document.querySelector('.collection-body-editor .cm-content').focus()`);await cdp('Input.dispatchKeyEvent',{type:'keyDown',key:'a',code:'KeyA',windowsVirtualKeyCode:65,modifiers:2});await cdp('Input.dispatchKeyEvent',{type:'keyUp',key:'a',code:'KeyA',windowsVirtualKeyCode:65,modifiers:2});await cdp('Input.insertText',{text:body});const actual=await send(`https://127.0.0.1:${port}/body`);assert.equal(actual.protocol,expected);assert.equal(actual.size,Buffer.byteLength(body));assert.equal(actual.sha256,createHash('sha256').update(body).digest('hex'));pass(`${label} carries the exact UTF-8 request body`);
    }
    const path=join(folder,'protocol-upload.bin'),size=64*1024*1024,fd=openSync(path,'w');try{writeSync(fd,Buffer.from('prefix'));ftruncateSync(fd,size);}finally{closeSync(fd);}const hash=createHash('sha256');hash.update('prefix');const zero=Buffer.alloc(65536);for(let left=size-6;left;){const count=Math.min(left,zero.length);hash.update(zero.subarray(0,count));left-=count;}const expectedHash=hash.digest('hex');
    await configTab('请求体');await choose('[aria-label="请求体类型"]','文件');await click('.collection-body-file .button');await nativeFileDialog('select',path);await wait(`document.querySelector('.collection-body-file')?.textContent.includes('protocol-upload.bin')&&!document.querySelector('.collection-body-file .button')?.disabled`);
    for(const [label,port] of [['HTTP/2',ports.httpsPort],['HTTP/3',ports.http3Port]]){await configTab('设置');await choose('[aria-label="协议"]',label);const actual=await send(`https://127.0.0.1:${port}/upload`);assert.equal(actual.size,size);assert.equal(actual.sha256,expectedHash);pass(`${label} streams a real 64 MiB Windows file with its exact hash`);}
    await text('.collection-url-label input',`https://127.0.0.1:${ports.http3Port}/backpressure`);await saveConfig();const count=wire.length;await click('[aria-label="发送请求"]');await until(()=>wire.length===count+1);await delay(300);await click('.collection-tab[data-selected=true] button[aria-label^="关闭 "]');await wait(`!document.querySelector('.collection-tab[data-node-id="${requestId}"]')`);writeFileSync(path,Buffer.from('released'));pass('closing a backpressured HTTP/3 upload waits for its real Windows file handle to close');
    await openRecord(requestId);await configTab('请求体');await choose('[aria-label="请求体类型"]','无');await choose('[aria-label="请求方法"]','CONNECT');await configTab('设置');await choose('[aria-label="协议"]','HTTP/1.1');
    const cert={key:readFileSync(join(folder,'server-key.pem')),cert:readFileSync(join(folder,'server.pem'))};
    for(const [host,port,secure] of [['127.0.0.2',80,false],['127.0.0.2',443,true],['::1',80,false],['::1',443,true]]){
      const server=secure?createHttpsServer({...cert,ALPNProtocols:['http/1.1']}):createServer();let target;
      server.on('connect',(request,socket)=>{socket.on('error',()=>{});target={url:request.url,host:request.headers.host};socket.end('HTTP/1.1 200 Connection Established\r\n\r\n');});server.on('connection',connection=>{connection.on('error',()=>{});connections.add(connection);connection.on('close',()=>connections.delete(connection));});server.on('secureConnection',socket=>socket.on('error',()=>{}));server.on('tlsClientError',()=>{});
      await new Promise((resolve,reject)=>{server.once('error',reject);server.listen(port,host,resolve);});listeners.push(server);const authority=host.includes(':')?`[${host}]`:host;
      await text('.collection-url-label input',`${secure?'https':'http'}://${authority}/`);await click('[aria-label="发送请求"]');await until(()=>target);await wait(`document.querySelector('.collection-response-summary strong')?.textContent==='200'&&!!document.querySelector('[aria-label="发送请求"]:not(:disabled)')`);assert.deepEqual(target,{url:`${authority}:${port}`,host:`${authority}:${port}`});pass(`CONNECT preserves ${authority}:${port} authority and default port over ${secure?'TLS':'TCP'}`);
      for(const connection of connections)connection.destroy();await new Promise(resolve=>server.close(resolve));listeners.pop();
    }
    await choose('[aria-label="请求方法"]','GET');await text('.collection-url-label input',`https://127.0.0.1:${ports.http3Port}/restore`);await configTab('设置');await choose('[aria-label="协议"]','HTTP/3');await saveConfig();console.log(JSON.stringify({passed,failed:0,ports,fixturePid:child.pid}));
  } finally {
    for(const connection of connections)connection.destroy();for(const listener of listeners)await new Promise(resolve=>listener.close(resolve));
    const exited=new Promise(resolve=>child.once('exit',resolve));child.stdin.end('stop\n');if(child.exitCode===null){const timeout=Symbol();const result=await Promise.race([exited,delay(5000).then(()=>timeout)]);if(result===timeout){child.kill();await exited;throw new Error('Protocol fixture required forced cleanup');}}
  }
}

async function captureFollowing(requestId, folder) {
  const connections = new Set(), wire = [];
  const listeners = [];
  const serve = (request, response) => {
    assert.ok(wire.length < 32);
    const chunks = []; let size = 0;
    request.on('data', bytes => { size += bytes.length; assert.ok(size <= 65536); chunks.push(bytes); });
    request.on('end', () => {
      wire.push({ method: request.method, url: request.url, headers: request.headers, body: Buffer.concat(chunks).toString() });
      if (request.url === '/stall') return;
      response.setHeader('Content-Type', 'application/json'); response.setHeader('Connection', 'close');
      response.end(JSON.stringify(wire.at(-1)));
    });
  };
  async function listen(server) {
    server.on('connection', socket => { socket.on('error', () => {}); connections.add(socket); socket.on('close', () => connections.delete(socket)); });
    server.on('secureConnection', socket => socket.on('error', () => {})); server.on('tlsClientError', () => {});
    await new Promise((resolve, reject) => { server.once('error', reject); server.listen(0, '127.0.0.1', resolve); });
    listeners.push(server); return server.address().port;
  }
  const httpPort = await listen(createServer(serve));
  const tlsPort = await listen(createHttpsServer({ key: readFileSync(join(folder, 'server-key.pem')), cert: readFileSync(join(folder, 'server.pem')) }, serve));
  const probe = createServer(); await new Promise(resolve => probe.listen(0, '127.0.0.1', resolve));
  const capturePort = probe.address().port; await new Promise(resolve => probe.close(resolve));
  const certificateBefore = await command('getCaptureCertificate', []);
  const trustedUpstream = process.argv[5] === "trusted-upstream";
  const tlsStatus = trustedUpstream ? 200 : 502;
  let started = false;
  async function until(check) { const deadline = Date.now() + 8000; while (!(await check())) { assert.ok(Date.now() < deadline); await delay(40); } }
  async function send(url, status = 200) {
    const before = wire.length, records = await command('listApiCaptures', []);
    await text('.collection-url-label input', url); await click('[aria-label="发送请求"]');
    if (status === 200) await until(() => wire.length > before);
    await wait(`document.querySelector('.collection-response-summary strong')?.textContent===${literal(String(status))}&&!!document.querySelector('[aria-label="发送请求"]:not(:disabled)')`);
    await until(async () => (await command('listApiCaptures', [])).length > records.length);
    return (await command('listApiCaptures', [])).at(-1);
  }
  try {
    await openRecord(requestId); await choose('[aria-label="请求方法"]', 'GET');
    if (await evaluate(`document.querySelector('[aria-label="跟随调试"]').getAttribute('aria-pressed')==='true'`)) await click('[aria-label="跟随调试"]');
    await configTab('设置'); await choose('[aria-label="协议"]', '自动');
    if (!(await evaluate(`document.querySelector('[aria-label="SSL 证书校验"]').checked`))) await click('[aria-label="SSL 证书校验"]');
    const previousRecords = await command('listApiCaptures', []);
    assert.ok(previousRecords.every(record => record.collectionSource?.nodeId === requestId), 'fixture cleanup only touches this fixture request');
    await command('clearApiCapture', []);
    assert.ok(await evaluate(`document.querySelector('[aria-label="跟随调试"]').disabled`)); pass('following is disabled with an explanation before capture starts');
    await command('startApiCapture', [{ ip: '127.0.0.1', port: capturePort, systemProxy: false }]); started = true;
    await wait(`!document.querySelector('[aria-label="跟随调试"]').disabled`);
    await click('[aria-label="跟随调试"]'); assert.equal(await evaluate(`document.querySelector('[aria-label="跟随调试"]').getAttribute('aria-pressed')`), 'true');
    const originalTheme = await evaluate(`(async()=>(await import('/src/stores/ui-store.ts')).useUiStore.getState().theme)()`);
    try {
      for (const theme of ['light', 'dark', 'system']) {
        await evaluate(`(async()=>(await import('/src/stores/ui-store.ts')).useUiStore.getState().setTheme(${literal(theme)}))()`);
        await point('[aria-label="跟随调试"]'); await delay(200); await point('[aria-label="跟随调试"]', 'mousePressed'); await delay(150);
        assert.ok(await evaluate(`{const e=document.querySelector('[aria-label="跟随调试"]'),p=document.createElement('span');p.style.background='var(--split-pane-item-selected)';p.style.color='var(--primary)';e.append(p);const a=getComputedStyle(e),b=getComputedStyle(p),ok=a.backgroundColor===b.backgroundColor&&a.color===b.color;p.remove();ok;}`));
        // Release outside the control so the visual active check does not toggle it.
        await cdp('Input.dispatchMouseEvent', { type: 'mouseReleased', x: 1, y: 1, button: 'left', clickCount: 1 });
        await cdp('Input.dispatchKeyEvent', { type: 'keyDown', key: 'Tab', windowsVirtualKeyCode: 9 });
        await cdp('Input.dispatchKeyEvent', { type: 'keyUp', key: 'Tab', windowsVirtualKeyCode: 9 });
        await evaluate(`document.querySelector('[aria-label="跟随调试"]').focus()`);
        assert.ok(await evaluate(`{const e=document.querySelector('[aria-label="跟随调试"]');e.matches(':focus-visible')&&parseFloat(getComputedStyle(e).outlineWidth)>0;}`));
        pass(`${theme} follow toggle keeps selected colors through hover/active and exposes keyboard focus`);
      }
    } finally { await cdp('Input.dispatchMouseEvent', { type: 'mouseReleased', x: 1, y: 1, button: 'left', clickCount: 1 }); await evaluate(`(async()=>(await import('/src/stores/ui-store.ts')).useUiStore.getState().setTheme(${literal(originalTheme)}))()`); }
    const record = await send(`http://127.0.0.1:${httpPort}/echo`);
    assert.equal(record.collectionSource.nodeId, requestId); assert.equal(record.protocol, 'HTTP/1.1');
    assert.ok(!JSON.stringify(wire.at(-1)).includes(record.collectionSource.executionId)); pass('HTTP follows the existing capture listener and correlates the execution without a wire marker');
    await command('pauseApiCapture', [true]); await wait(`document.querySelector('[aria-label="发送请求"]').disabled`);
    assert.match(await evaluate(`document.querySelector('[aria-label="发送请求"]').title`), /暂停/); pass('paused capture blocks new followed requests with a reason');
    await click('[aria-label="跟随调试"]'); const count = (await command('listApiCaptures', [])).length;
    await text('.collection-url-label input', `http://127.0.0.1:${httpPort}/off`); const beforeOff = wire.length;
    await click('[aria-label="发送请求"]'); await until(() => wire.length > beforeOff);
    await wait(`!!document.querySelector('[aria-label="发送请求"]:not(:disabled)')`);
    assert.equal((await command('listApiCaptures', [])).length, count); pass('turning follow off bypasses the paused application capture listener');
    await command('pauseApiCapture', [false]);
    await configTab('设置');
    for (const label of ['HTTP/2', 'HTTP/3']) { await choose('[aria-label="协议"]', label); assert.ok(await evaluate(`document.querySelector('[aria-label="跟随调试"]').disabled`)); }
    pass('forced HTTP/2 and HTTP/3 disable following without changing the selected protocol');
    await choose('[aria-label="协议"]', '自动'); await click('[aria-label="跟随调试"]');
    await click('[aria-label="协议"]'); await wait(`document.querySelectorAll('[role=option]').length===4`);
    assert.ok(await evaluate(`[...document.querySelectorAll('[role=option]')].filter(e=>['HTTP/2','HTTP/3'].includes(e.textContent)).every(e=>e.getAttribute('aria-disabled')==='true')`));
    await cdp('Input.dispatchKeyEvent', { type: 'keyDown', key: 'Escape', windowsVirtualKeyCode: 27 });
    await cdp('Input.dispatchKeyEvent', { type: 'keyUp', key: 'Escape', windowsVirtualKeyCode: 27 }); pass('active following explains and disables incompatible protocol options');
    const strictRecord = await send(`https://localhost:${tlsPort}/strict`, tlsStatus);
    if (trustedUpstream) assert.equal(strictRecord.serverAddress, "127.0.0.1:8888");
    pass(trustedUpstream ? "HTTPS following preserves the existing trusted local upstream; direct TLS rejection is covered by isolated Rust tests" : "HTTPS following keeps upstream certificate validation enabled");
    await click('[aria-label="SSL 证书校验"]');
    const tlsRecord = await send(`https://localhost:${tlsPort}/unchecked`);
    assert.equal(tlsRecord.collectionSource.nodeId, requestId); pass('HTTPS follows with a privately trusted local CA and no system trust installation');
    await click('[aria-label="SSL 证书校验"]'); await send(`https://localhost:${tlsPort}/strict-again`, tlsStatus); pass(trustedUpstream ? 'SSL validation returns to enabled and HTTPS continues through the preserved upstream' : 'disabling upstream SSL validation is scoped to the request');
    await configTab('授权'); await choose('[aria-label="授权类型"]', 'Bearer Token');
    await click('.collection-authorization .collection-secret-value'); await enterSecret('native-follow-private-token');
    const protectedRecord = await send(`http://127.0.0.1:${httpPort}/protected`);
    assert.equal(wire.at(-1).headers.authorization, 'Bearer native-follow-private-token');
    const detail = await command('getApiCapture', [protectedRecord.id]);
    assert.ok(!JSON.stringify(detail).includes('native-follow-private-token'));
    assert.ok(!(await command('exportApiCaptureCurl', [[protectedRecord.id]])).includes('native-follow-private-token')); pass('capture details and cURL export mask protected collection credentials while the server receives them');
    await choose('[aria-label="授权类型"]', '无');
    await text('.collection-url-label input', `http://127.0.0.1:${httpPort}/stall`); const beforeStall = wire.length;
    await click('[aria-label="发送请求"]'); await until(() => wire.length > beforeStall);
    await command('stopApiCapture', []); started = false;
    await wait(`!!document.querySelector('[aria-label="发送请求"]:disabled')&&document.querySelector('.collection-http-response')?.textContent.includes('调试捕获已停止')`); pass('stopping capture terminates the in-flight followed request');
    await click('[aria-label="跟随调试"]'); await saveConfig();
    const certificateAfter = await command('getCaptureCertificate', []); assert.equal(certificateAfter.installed, certificateBefore.installed);
    await click('.capture-navigation > button:first-of-type');
    await wait(`!!document.querySelector('[data-capture-id="${protectedRecord.id}"]')`);
    assert.ok(await evaluate(`document.querySelector('[data-capture-id="${protectedRecord.id}"]').textContent.includes('集合 · 跟随调试')`));
    await evaluate(`document.querySelector('[data-capture-id="${protectedRecord.id}"]').dispatchEvent(new KeyboardEvent('keydown',{key:'Enter',bubbles:true}))`);
    await wait(`document.querySelector('.capture-inspector')?.textContent.includes(${literal(protectedRecord.collectionSource.executionId)})&&document.querySelector('.capture-inspector')?.textContent.includes(${literal(requestId)})`);
    assert.ok(!(await evaluate(`document.querySelector('.capture-inspector').textContent`)).includes('native-follow-private-token'));
    pass('the real debug table identifies the followed request and its inspector shows both source IDs without credentials');
    await click('[aria-label="关闭捕获详情"]'); await click('.capture-collection'); await wait(`!!document.querySelector('.api-collections')?.getBoundingClientRect().width`);
    await command('clearApiCapture', []); pass('capture remains a single listener and does not change system certificate trust');
    console.log(JSON.stringify({ passed, failed: 0, ports: [httpPort, tlsPort, capturePort], connections: connections.size }));
  } finally {
    if (started) await command('stopApiCapture', []);
    for (const socket of connections) socket.destroy();
    for (const server of listeners) await new Promise(resolve => server.close(resolve));
  }
}

async function scriptTools(requestId, folder) {
  const definition = await openRecord(requestId);
  assert.ok(definition.ancestors[0]?.name.startsWith('接口集合验收-'));
  await configTab('脚本'); await wait(`!!document.querySelector('.collection-script-editor .cm-content')`);
  const content = () => evaluate(`document.querySelector('.collection-script-editor .cm-content').textContent`);
  for (const label of ['Python 环境','导入 Python 脚本','导出 Python 脚本','插入 Python 模板','清空 Python 脚本']) assert.ok(await evaluate(`!!document.querySelector('[aria-label=${literal(label)}]')`));
  if(await content()) {await click('[aria-label="清空 Python 脚本"]');await wait(`!!document.querySelector('[role=alertdialog]')`);await evaluate(`[...document.querySelectorAll('[role=alertdialog] button')].find(e=>e.textContent==='清空').click()`);await wait(`document.querySelector('.collection-script-editor .cm-content')?.textContent===''`);}
  if(await evaluate(`document.querySelector('[aria-label="启用 Python 脚本"]').checked`)){await click('[aria-label="启用 Python 脚本"]');await evaluate(`new Promise(r=>requestAnimationFrame(()=>requestAnimationFrame(r)))`);}
  assert.ok(await evaluate(`document.querySelector('[aria-label="导出 Python 脚本"]').disabled&&document.querySelector('[aria-label="清空 Python 脚本"]').disabled`)); pass('the shared Python editor exposes all tools and disables empty export/clear');
  await click('[aria-label="插入 Python 模板"]'); await wait(`document.querySelector('.collection-script-editor .cm-content').textContent.includes('def before_request')`);
  await wait(`[...document.querySelectorAll('.collection-script-editor .cm-content span')].some(e=>e.textContent==='def')&&!document.querySelector('.collection-script-editor .cm-content').textContent.includes('must-not-run')`);
  assert.ok(await evaluate(`{const e=[...document.querySelectorAll('.collection-script-editor .cm-content span')].find(e=>e.textContent==='def');!!e&&getComputedStyle(e).color!==getComputedStyle(document.querySelector('.cm-content')).color;}`)); pass('the request template uses real Python syntax highlighting');
  await click('[aria-label="启用 Python 脚本"]'); await saveConfig(); assert.equal((await command('getApiCollectionDefinition',[requestId])).configuration.script.enabled,true);
  const marker = join(folder,'import-ran.txt'); const input = join(folder,'请求脚本.py');
  const code = `from pathlib import Path\nPath(${JSON.stringify(marker)}).write_text('must-not-run')\n\ndef before_request(request):\n    return request\n`;
  writeFileSync(input,Buffer.from('\ufeff'+code));
  await click('[aria-label="导入 Python 脚本"]'); await nativeFileDialog('select',input,'导入 Python 脚本'); await wait(`!!document.querySelector('[role=alertdialog]')`);
  await evaluate(`[...document.querySelectorAll('[role=alertdialog] button')].find(e=>e.textContent==='取消').click()`); await wait(`!document.querySelector('[role=alertdialog]')`); assert.ok(!(await content()).includes('must-not-run')); pass('import replacement can be cancelled while preserving the existing draft');
  await click('[aria-label="导入 Python 脚本"]'); await nativeFileDialog('select',input,'导入 Python 脚本'); await wait(`!!document.querySelector('[role=alertdialog]')`);
  await evaluate(`[...document.querySelectorAll('[role=alertdialog] button')].find(e=>e.textContent==='替换').click()`); await wait(`document.querySelector('.cm-content').textContent.includes('must-not-run')`); await saveConfig();
  assert.equal((await command('getApiCollectionDefinition',[requestId])).configuration.script.code,code);
  assert.ok(await evaluate(`document.querySelector('[aria-label="启用 Python 脚本"]').checked`));
  assert.throws(()=>readFileSync(marker)); pass('UTF-8 BOM and a Unicode filename import exactly without executing enabled code');
  const exported = join(folder,'exported.py'); await click('[aria-label="导出 Python 脚本"]'); await nativeFileDialog('select',exported,'导出 Python 脚本');
  await wait(`!document.querySelector('[aria-label="导出 Python 脚本"]').disabled`); assert.equal(readFileSync(exported,'utf8'),code); pass('the native save dialog exports the exact script bytes');
  const originalTheme = await evaluate(`(async()=>(await import('/src/stores/ui-store.ts')).useUiStore.getState().theme)()`);
  try { for (const theme of ['light','dark','system']) {
    await evaluate(`(async()=>(await import('/src/stores/ui-store.ts')).useUiStore.getState().setTheme(${literal(theme)}))()`); await delay(160);
    await click('[aria-label="清空 Python 脚本"]'); await wait(`!!document.querySelector('[role=alertdialog]')`);
    assert.ok(await evaluate(`{const e=[...document.querySelectorAll('[role=alertdialog] button')].find(e=>e.textContent==='清空'),p=document.createElement('span');p.style.background='var(--dialog-delete-background)';e.append(p);const ok=getComputedStyle(e).backgroundColor===getComputedStyle(p).backgroundColor;p.remove();ok;}`));
    await evaluate(`[...document.querySelectorAll('[role=alertdialog] button')].find(e=>e.textContent==='取消').click()`); await wait(`!document.querySelector('[role=alertdialog]')`);
    assert.ok((await content()).includes('must-not-run')); pass(`${theme} script clearing uses the shared destructive confirmation and cancellation keeps code`);
  } } finally { await evaluate(`(async()=>(await import('/src/stores/ui-store.ts')).useUiStore.getState().setTheme(${literal(originalTheme)}))()`); }
  await click('[aria-label="清空 Python 脚本"]'); await wait(`!!document.querySelector('[role=alertdialog]')`); await evaluate(`[...document.querySelectorAll('[role=alertdialog] button')].find(e=>e.textContent==='清空').click()`);
  await wait(`document.querySelector('.cm-content').textContent===''`); assert.ok(await evaluate(`document.querySelector('[aria-label="启用 Python 脚本"]').checked`)); await click('[aria-label="启用 Python 脚本"]'); await saveConfig(); pass('clear and the enabled flag remain independent and save through generated IPC');
  await click('[aria-label="导入 Python 脚本"]'); await nativeFileDialog('cancel','','导入 Python 脚本'); await wait(`!document.querySelector('[aria-label="导入 Python 脚本"]').disabled`); assert.equal(await content(),''); pass('native import cancellation leaves a clean empty draft');
  const bad = join(folder,'invalid.py'); writeFileSync(bad,Buffer.from([255,254])); await click('[aria-label="导入 Python 脚本"]'); await nativeFileDialog('select',bad,'导入 Python 脚本'); await wait(`[...document.querySelectorAll('[data-sonner-toast]')].some(e=>e.textContent.includes('UTF-8'))`); assert.equal(await content(),''); pass('invalid UTF-8 is rejected without replacing the script');
  const large = join(folder,'oversize.py'); writeFileSync(large,Buffer.alloc(262145,120)); await click('[aria-label="导入 Python 脚本"]'); await nativeFileDialog('select',large,'导入 Python 脚本'); await wait(`[...document.querySelectorAll('[data-sonner-toast]')].some(e=>e.textContent.includes('256 KiB'))`); assert.equal(await content(),''); pass('oversize imports are rejected before editor state changes');
  for (const node of [definition.ancestors[0],definition.ancestors[1]]) {
    await openRecord(node.id); await configTab('脚本'); await click('[aria-label="插入 Python 模板"]'); await wait(`document.querySelector('.cm-content')?.textContent.includes('before_request')`); await saveConfig();
    assert.ok((await command('getApiCollectionDefinition',[node.id])).configuration.script.code.includes('before_request'));
    await click('[aria-label="清空 Python 脚本"]'); await wait(`!!document.querySelector('[role=alertdialog]')`); await evaluate(`[...document.querySelectorAll('[role=alertdialog] button')].find(e=>e.textContent==='清空').click()`); await saveConfig();
  }
  pass('collection and folder configuration reuse the same script tools and persistence');
  await openRecord(requestId); await configTab('脚本'); console.log(JSON.stringify({passed,failed:0}));
}

async function setPythonScript(id,source,enabled=true) {
    await openRecord(id);await configTab('脚本');await wait(`!!document.querySelector('.collection-script-editor .cm-content')`);
    await evaluate(`document.querySelector('.collection-script-editor .cm-content').focus()`);
    await cdp('Input.dispatchKeyEvent',{type:'keyDown',key:'a',code:'KeyA',windowsVirtualKeyCode:65,modifiers:2});await cdp('Input.dispatchKeyEvent',{type:'keyUp',key:'a',code:'KeyA',windowsVirtualKeyCode:65,modifiers:2});if(source)await cdp('Input.insertText',{text:source});else{await cdp('Input.dispatchKeyEvent',{type:'keyDown',key:'Backspace',code:'Backspace',windowsVirtualKeyCode:8});await cdp('Input.dispatchKeyEvent',{type:'keyUp',key:'Backspace',code:'Backspace',windowsVirtualKeyCode:8});}await evaluate(`new Promise(r=>requestAnimationFrame(()=>requestAnimationFrame(r)))`);
    if(await evaluate(`document.querySelector('[aria-label="启用 Python 脚本"]').checked`)!==enabled)await click('[aria-label="启用 Python 脚本"]');
    await evaluate(`new Promise(r=>requestAnimationFrame(()=>requestAnimationFrame(r)))`);if(!await evaluate(`document.querySelector('.collection-breadcrumb button[aria-label=保存接口配置]').disabled`))await saveConfig();assert.equal((await command('getApiCollectionDefinition',[id])).configuration.script.code,source);
  }

async function pythonExecution(requestId, folder) {
  const definition=await openRecord(requestId),[root,parent,nested]=definition.ancestors;
  assert.ok(root.name.startsWith('接口集合验收-'));
  const code=setPythonScript;
  const wire=[],connections=new Set();const server=createServer((request,response)=>{assert.ok(wire.length<16);const chunks=[];request.on('data',chunk=>chunks.push(chunk));request.on('end',()=>{wire.push({url:request.url,headers:request.headers,body:Buffer.concat(chunks).toString('utf8')});response.setHeader('Connection','close');response.setHeader('Content-Type','application/json');response.end(JSON.stringify(wire.at(-1)));});});
  server.on('connection',connection=>{assert.ok(connections.size<4);connections.add(connection);connection.on('close',()=>connections.delete(connection));});await new Promise(resolve=>server.listen(0,'127.0.0.1',resolve));
  const target=`http://127.0.0.1:${server.address().port}/native`;
  try {
    await code(root.id,"def before_request(request):\n    request['parameters'].append({'key':'chain','value':'root'})\n    return request\n");
    await configTab('授权');await choose('[aria-label="授权类型"]','Bearer Token');await click('.collection-authorization .collection-secret-value');await enterSecret('native-runner-private');await saveConfig();
    await code(parent.id,"def before_request(request):\n    next(p for p in request['parameters'] if p['key']=='chain')['value'] += '-folder'\n    return request\n");await code(nested.id,'');
    const hook="import os\ndef before_request(request):\n    next(p for p in request['parameters'] if p['key']=='chain')['value'] += '-leaf'\n    request['url'] += '/executed?extra=中文'\n    request['headers'].append({'name':'X-Script','value':'native'})\n    request['body']={'kind':'json','text':'{\"script\":\"中文\"}','formData':[],'file':None}\n    print(request['headers'][0]['value'])\n    print('输出中文')\n    os.write(1,b'fd-native\\n')\n    return request\n";
    await code(requestId,hook);await text('.collection-url-label input',target);await saveConfig();await click('[aria-label="发送请求"]');await wait(`document.querySelector('.collection-response-summary strong')?.textContent==='200'&&!!document.querySelector('[aria-label="发送请求"]:not(:disabled)')`);
    assert.equal(wire.length,1);assert.ok(wire[0].url.startsWith('/native/executed?'));const observed=new URL(target+wire[0].url);assert.equal(observed.searchParams.get('chain'),'root-folder-leaf');assert.equal(observed.searchParams.get('extra'),'中文');assert.equal(wire[0].headers['x-script'],'native');assert.equal(wire[0].headers.authorization,'Bearer native-runner-private');assert.equal(wire[0].body,'{"script":"中文"}');assert.equal(Number(wire[0].headers['content-length']),Buffer.byteLength(wire[0].body));pass('the native inherited Python chain changes real query, header and body bytes before derived headers');
    await wait(`!![...document.querySelectorAll('.collection-http-response [role=tab]')].find(e=>e.textContent==='脚本输出')`);await evaluate(`[...document.querySelectorAll('.collection-http-response [role=tab]')].find(e=>e.textContent==='脚本输出').dispatchEvent(new MouseEvent('mousedown',{bubbles:true,cancelable:true,button:0}))`);await wait(`document.querySelector('.collection-response-content .cm-content')?.textContent.includes('fd-native')`);
    assert.ok(await evaluate(`document.querySelector('.collection-response-content').textContent.includes('输出中文')&&!document.querySelector('.collection-response-content').textContent.includes('native-runner-private')`));pass('print, Unicode and raw stdout use the redacted bounded output viewer');
    await click('[aria-label="Python 环境"]');await wait(`document.querySelector('[aria-label="集合环境状态"]')?.textContent.includes('修订 1')`);await click('[aria-label="关闭 Python 环境"]');pass('the first enabled request automatically creates and self-tests its collection venv');
    const theme=await evaluate(`(async()=>(await import('/src/stores/ui-store.ts')).useUiStore.getState().theme)()`);
    try {for(const value of ['light','dark','system']){await evaluate(`(async()=>(await import('/src/stores/ui-store.ts')).useUiStore.getState().setTheme(${literal(value)}))()`);await delay(120);assert.ok(await evaluate(`{const e=document.querySelector('.collection-response-content');e.scrollWidth<=e.clientWidth+1;}`));pass(`${value} script output stays within its existing response panel`);}}finally{await evaluate(`(async()=>(await import('/src/stores/ui-store.ts')).useUiStore.getState().setTheme(${literal(theme)}))()`);}
    const count=wire.length;
    for(const [source,message] of [["def before_request(:",'语法错误'],["def before_request(request):\n    raise RuntimeError('never-log-this')",'运行异常'],["def before_request(request):\n    request['headers'].append({'name':'Host','value':'bad'})\n    return request",'脚本不能设置']]){
      await code(requestId,source);await click('[aria-label="发送请求"]');await wait(`document.querySelector('.collection-response-summary strong')?.textContent==='请求失败'&&!!document.querySelector('[aria-label="发送请求"]:not(:disabled)')`);await wait(`document.querySelector('.collection-http-response')?.textContent.includes(${literal(message)})`);assert.equal(wire.length,count);assert.equal((await command('getApiCollectionDefinition',[requestId])).configuration.script.code,source);pass(`native ${message} preserves the saved script and sends no network request`);
    }
    const marker=join(folder,'native-runner-loop.txt');writeFileSync(marker,'');await code(requestId,`import os\nfrom pathlib import Path\ndef before_request(request):\n    Path(${JSON.stringify(marker)}).write_text(str(os.getpid()))\n    while True: pass\n`);await click('[aria-label="发送请求"]');const until=Date.now()+10000;while(true){try{assert.ok(Number(readFileSync(marker,'utf8'))>0);break;}catch{assert.ok(Date.now()<until);await delay(40);}}
    const runnerPid=Number(readFileSync(marker,'utf8'));
    async function processCheck(exited) {await new Promise((resolve,reject)=>{
      const script=exited?`if(Get-Process -Id ${runnerPid} -ErrorAction SilentlyContinue){exit 1}`:`$p=Get-CimInstance Win32_Process -Filter 'ProcessId=${runnerPid}';if(!$p -or $p.CommandLine -like '*native-runner-private*' -or $p.CommandLine -like '*native-runner-loop.txt*'){exit 1}`;
      const probe=spawn('powershell.exe',['-NoProfile','-Command',script],{windowsHide:true,stdio:'ignore'});const timer=setTimeout(()=>{probe.kill();reject(new Error('Owned runner PID query timed out'));},3000);probe.on('error',error=>{clearTimeout(timer);reject(error);});probe.on('exit',code=>{clearTimeout(timer);code===0?resolve():reject(new Error('Owned runner process boundary failed'));});
    });}
    await processCheck(false);pass('the real runner command line contains no request credential or user script');
    await click('[aria-label="取消请求"]');await wait(`document.querySelector('.collection-response-summary strong')?.textContent==='已取消'&&!!document.querySelector('[aria-label="发送请求"]:not(:disabled)')`);await processCheck(true);assert.equal(wire.length,count);pass('native cancellation terminates a live infinite Python loop before network send');
    await code(requestId,'',false);await code(nested.id,'',false);await code(parent.id,'',false);await code(root.id,'',false);await openRecord(requestId);console.log(JSON.stringify({passed,failed:0}));
  } finally {for(const connection of connections)connection.destroy();await new Promise(resolve=>server.close(resolve));}
}

async function pythonExecutionClose(requestId,folder,closeTab) {
  const marker=join(folder,closeTab?'native-tab-loop.txt':'native-exit-loop.txt');writeFileSync(marker,'');
  const source=`import os,time\nfrom pathlib import Path\ndef before_request(request):\n    Path(${JSON.stringify(marker)}).write_text(str(os.getpid()))\n    try:\n        while True: time.sleep(0.02)\n    finally:\n        Path(${JSON.stringify(marker+'.done')}).write_text('released')\n`;
  await setPythonScript(requestId,source);await click('[aria-label="发送请求"]');const deadline=Date.now()+10000;let pid;
  while(!pid){try{pid=Number(readFileSync(marker,'utf8'));}catch{}if(!pid){assert.ok(Date.now()<deadline);await delay(40);}}
  pass('a saved native request enters a real Python loop');
  if(closeTab){
    await click('.collection-tab[data-selected=true] button[aria-label^="关闭 "]');await wait(`!document.querySelector('.collection-tab[data-node-id="${requestId}"]')`);
    await new Promise((resolve,reject)=>{const query=spawn('powershell.exe',['-NoProfile','-Command',`if(Get-Process -Id ${pid} -ErrorAction SilentlyContinue){exit 1}`],{windowsHide:true,stdio:'ignore'});const timer=setTimeout(()=>{query.kill();reject(new Error('Owned PID probe timed out'));},3000);query.on('error',error=>{clearTimeout(timer);reject(error);});query.on('exit',code=>{clearTimeout(timer);code===0?resolve():reject(new Error('Closed tab left its runner alive'));});});
    assert.equal(readFileSync(marker+'.done','utf8'),'released');pass('closing a running request tab waits for cooperative exit and the real PID to disappear');
    await setPythonScript(requestId,'',false);
  }
  console.log(JSON.stringify({passed,failed:0,liveRunnerPid:closeTab?null:pid}));
}

async function pythonEnvironment(requestId, restore = false) {
  await openRecord(requestId); await configTab('脚本'); await click('[aria-label="Python 环境"]');
  async function button(label) { await wait(`(()=>{const e=[...document.querySelectorAll('.collection-python-dialog button')].find(e=>e.textContent===${literal(label)});return !!e&&!e.disabled;})()`); await evaluate(`[...document.querySelectorAll('.collection-python-dialog button')].find(e=>e.textContent===${literal(label)}).click()`); }
  if (restore) {
    await wait(`document.querySelector('[aria-label="集合环境状态"]').textContent.includes('修订 2')`);
    pass('restart restores the collection-owned ready environment and revision');
    await button('清理环境'); await wait(`!!document.querySelector('[role=alertdialog]')`);
    await evaluate(`[...document.querySelectorAll('[role=alertdialog] button')].find(e=>e.textContent==='清理').click()`);
    await wait(`!document.querySelector('[role=alertdialog]')&&document.querySelector('[aria-label="集合环境状态"]').textContent.includes('尚未创建')`);
    pass('confirmed clear removes the owned environment and refreshes its status');
  }
  await button('检测并测试'); await wait(`!!document.querySelector('[aria-label="Python 解释器"]')&&!document.querySelector('[aria-label="Python 解释器"]').disabled`);
  assert.match(await evaluate(`document.querySelector('.collection-python-discovery').textContent`),/uv 0\.9\./); pass('native Python and uv discovery completes real isolated capability tests');
  await button('创建并自检'); await wait(`document.querySelector('[aria-label="集合环境状态"]').textContent.includes('已就绪')&&!document.querySelector('.collection-python-tools button')?.disabled`); pass('uv creates a collection environment offline and self-tests its final location');
  const before = await evaluate(`document.querySelector('[aria-label="集合环境状态"]').textContent`); await button('测试已有环境'); await wait(`![...document.querySelectorAll('.collection-python-dialog button')].find(e=>e.textContent==='测试已有环境')?.disabled`);
  assert.equal(await evaluate(`document.querySelector('[aria-label="集合环境状态"]').textContent`),before); pass('testing an existing environment preserves its revision');
  await button('重建环境'); await wait(`document.querySelector('[aria-label="集合环境状态"]').textContent.includes('修订 2')`); pass('rebuild validates the replacement and increments the owned revision');
  await button('清理环境'); await wait(`!!document.querySelector('[role=alertdialog]')`); await evaluate(`[...document.querySelectorAll('[role=alertdialog] button')].find(e=>e.textContent==='取消').click()`); await wait(`!document.querySelector('[role=alertdialog]')`); assert.ok((await evaluate(`document.querySelector('[aria-label="集合环境状态"]').textContent`)).includes('已就绪')); pass('environment deletion can be cancelled');
  const original = await evaluate(`(async()=>(await import('/src/stores/ui-store.ts')).useUiStore.getState().theme)()`);
  try { for(const theme of ['light','dark','system']) {
    await evaluate(`(async()=>(await import('/src/stores/ui-store.ts')).useUiStore.getState().setTheme(${literal(theme)}))()`); await delay(150);
    assert.ok(await evaluate(`{const e=document.querySelector('.collection-python-dialog');e.scrollWidth<=e.clientWidth+1;}`));
    if(process.argv[4]) { const picture=await cdp('Page.captureScreenshot',{format:'png'});writeFileSync(join(process.argv[4],`python-${theme}.png`),Buffer.from(picture.data,'base64')); }
    pass(`${theme} Python dialog fits its semantic layout`);
  } } finally { await evaluate(`(async()=>(await import('/src/stores/ui-store.ts')).useUiStore.getState().setTheme(${literal(original)}))()`); }
  await click('[aria-label="关闭 Python 环境"]'); await wait(`!document.querySelector('.collection-python-dialog')`);
  console.log(JSON.stringify({passed,failed:0,persisted:true}));
}

const runtimeOrigin = process.argv[2] === 'shutdown' ? undefined : await evaluate('performance.timeOrigin');
try {
  if (['script','states','load'].includes(process.argv[2])) await evaluate(`(async()=>{const {useWorkspaceTabsStore:store}=await import('/src/stores/workspace-tabs-store.ts');window.__p9TabChanges=[];window.__p9Unsubscribe?.();window.__p9Clicks=[];window.__p9Click=e=>{window.__p9Clicks.push({name:e.target.closest('button')?.getAttribute('aria-label'),text:e.target.textContent.slice(0,50),x:e.clientX,y:e.clientY});if(window.__p9Clicks.length>8)window.__p9Clicks.shift();};document.addEventListener('pointerdown',window.__p9Click,true);document.addEventListener('click',window.__p9Click,true);window.__p9Unsubscribe=store.subscribe((next,previous)=>{if(next.tabPaths.length<previous.tabPaths.length){window.__p9TabChanges.push({paths:next.tabPaths,stack:new Error('tab removal').stack});if(window.__p9TabChanges.length>8)window.__p9TabChanges.shift();}});})()`);
  if (process.argv[2] !== "shutdown") await navigate();
  if (process.argv[2] === "cleanup") {
    const preview=await command('previewApiCollectionDeletion',[process.argv[3]]);
    assert.ok(preview.node.name.startsWith('接口集合验收-'),'only an explicitly selected fixture root can be cleaned');assert.equal(preview.node.kind,'collection');
    await command('mutateApiCollectionNavigation',[{mutationId:crypto.randomUUID(),nodeId:preview.node.id,expectedRevision:preview.node.revision,action:{type:'delete',expectedCount:preview.count},watchedIds:[]}]);
    console.log(JSON.stringify({deletedRoot:preview.node.id,count:preview.count}));
  } else if (process.argv[2] === "save-current") {
    if(await evaluate(`!!document.querySelector('.collection-tab[data-selected=true] [aria-label=未保存]')`))await saveConfig();
    console.log(JSON.stringify({saved:true}));
  } else if (process.argv[2] === "inspect") {
    const roots=await command('listApiCollectionNodes',[{parentId:null,offset:0,limit:100}]);
    console.log(JSON.stringify({roots:roots.items,dirty:await evaluate(`document.querySelectorAll('.collection-tab [aria-label=未保存]').length`)}));
  } else if (process.argv[2] === "shutdown") {
    assert.equal(await evaluate(`document.querySelectorAll('.collection-tab [aria-label=未保存]').length`),0,"all fixture tabs are saved before normal shutdown");
    const closed=new Promise(resolve=>socket.addEventListener('close',resolve,{once:true}));
    const closing=evaluate(`(async()=>{const {commands}=await import('/src/lib/ipc/bindings.ts');const guard=await commands.registerWindowCloseGuard();if(guard.status!=='ok')throw new Error(guard.error.message);const result=await commands.requestApplicationClose(guard.data);if(result.status!=='ok')throw new Error(result.error.message);return true;})()`);
    await Promise.race([closing,closed]);
    pass('owned development application accepts normal guarded shutdown');
    const applicationPid=Number(process.argv[3]);
    if(Number.isInteger(applicationPid)&&applicationPid>0){
      const deadline=Date.now()+6000;let exited=false;
      while(Date.now()<deadline){exited=await new Promise((resolve,reject)=>{const probe=spawn('powershell.exe',['-NoProfile','-Command',`if(Get-Process -Id ${applicationPid} -ErrorAction SilentlyContinue){exit 1}else{exit 0}`],{windowsHide:true,stdio:'ignore'});const timer=setTimeout(()=>{probe.kill();reject(new Error('Owned process-exit probe timed out'));},2000);probe.on('error',error=>{clearTimeout(timer);reject(error);});probe.on('exit',code=>{clearTimeout(timer);resolve(code===0);});});if(exited)break;await delay(100);}
      assert.ok(exited,'the owned native process exits after its window closes');pass('the native application process actually exits after normal shutdown');
    }
  } else if (process.argv[2] === "script") {
    await scriptTools(process.argv[3],process.argv[4]);
  } else if (process.argv[2] === "python-environment" || process.argv[2] === "python-restore") {
    await pythonEnvironment(process.argv[3], process.argv[2] === "python-restore");
  } else if (process.argv[2] === 'python-execution') {
    await pythonExecution(process.argv[3],process.argv[4]);
  } else if (process.argv[2] === 'python-close-tab' || process.argv[2] === 'python-start-exit') {
    await pythonExecutionClose(process.argv[3],process.argv[4],process.argv[2] === 'python-close-tab');
  } else if (process.argv[2] === 'python-lifecycle') {
    await openRecord(process.argv[3]);await configTab('脚本');await click('[aria-label="Python 环境"]');
    await wait(`!![...document.querySelectorAll('.collection-python-dialog button')].find(e=>e.textContent==='检测并测试'&&!e.disabled)`);
    await evaluate(`[...document.querySelectorAll('.collection-python-dialog button')].find(e=>e.textContent==='检测并测试').click()`);
    await wait(`!!document.querySelector('.collection-python-tools [role=status]')`);
    await click('[aria-label="关闭 Python 环境"]');await wait(`!document.querySelector('.collection-python-dialog')`);
    pass('closing the Python dialog cancels a pending probe and waits for release');
    await click('[aria-label="Python 环境"]');await wait(`document.querySelector('[aria-label="集合环境状态"]')?.textContent.includes('已就绪')`);await click('[aria-label="关闭 Python 环境"]');await wait(`!document.querySelector('.collection-python-dialog')`);
    pass('the dialog can reopen after cancellation with its ready environment preserved');
    await configTab('请求体');await choose('[aria-label="请求体类型"]','文件');await click('.collection-body-file .button');await nativeFileDialog('cancel');
    await wait(`!document.querySelector('.collection-body-file .button').disabled`);await choose('[aria-label="请求体类型"]','无');await evaluate(`new Promise(r=>requestAnimationFrame(()=>requestAnimationFrame(r)))`);if(!await evaluate(`document.querySelector('.collection-breadcrumb button[aria-label=保存接口配置]').disabled`))await saveConfig();
    pass('the shared native picker still cancels body selection and returns ownership');
    console.log(JSON.stringify({passed,failed:0}));
  } else if (process.argv[2] === "load") {
    const {loadAcceptance}=await import('./verify-api-collections-load.mjs');await loadAcceptance({command,evaluate,wait,click,text,delay,pass,cdp,get socket(){return socket;},connectCdp,disconnectCdp,navigate},process.argv[3],process.argv[4],Number(process.argv[5]),Number(process.argv[6]));console.log(JSON.stringify({passed,failed:0}));
  } else if (["consistency","consistency-environment","editor-surfaces","hmr","delete-fixture"].includes(process.argv[2])) {
    const module=await import('./verify-api-collections-consistency.mjs');const helpers={command,evaluate,wait,click,text,openRecord,configTab,choose,contextCreate,contextAction,saveConfig,delay,cdp,pass,point};
    if(process.argv[2]==="consistency")await module.consistency(helpers,process.argv[3],process.argv[4],Number(process.argv[5]));
    else if(process.argv[2]==="consistency-environment")await module.finishEnvironmentAudit(helpers);
    else if(process.argv[2]==="editor-surfaces")await module.editorSurfaces(helpers,process.argv[3],process.argv[4]);
    else if(process.argv[2]==="hmr")await module.hmrAudit(helpers,process.argv[4]);
    else await module.deleteFixture(helpers,process.argv[3],process.argv[4]);
    console.log(JSON.stringify({passed,failed:0}));
  } else if (process.argv[2] === "websocket") {
    const {websocketAcceptance}=await import('./verify-api-collections-websocket.mjs');
    await websocketAcceptance({command,evaluate,wait,click,text,openRecord,configTab,choose,saveConfig,contextCreate,addConfigRow,enterSecret,nativeFileDialog,cdp,pass,delay,point},process.argv[3],process.argv[4]);
    console.log(JSON.stringify({passed,failed:0}));
  } else if (process.argv[2] === "websocket-restore") {
    const definition=await openRecord(process.argv[3]);assert.equal(definition.websocket.message.format,'binaryFile');assert.ok(definition.websocket.message.text.text.includes('中文'));assert.equal(definition.websocket.message.text.json,'{"汉字":1}');assert.equal(definition.websocket.message.file.name,'message.bin');
    await wait(`document.querySelector('.collection-ws-file')?.textContent.includes('message.bin')`);assert.equal(await evaluate(`document.querySelector('.collection-ws-response strong').textContent`),'尚未连接');pass('native restart restores six-format drafts and file identity without starting a connection');console.log(JSON.stringify({passed,failed:0}));
  } else if (process.argv[2] === "capture") {
    await captureFollowing(process.argv[3], process.argv[4]);
  } else if (process.argv[2] === "http") {
    await httpRequests(process.argv[3]);
  } else if (process.argv[2] === "protocol-restore") {
    const definition=await openRecord(process.argv[3]);assert.equal(definition.http.settings.protocol,'http3');await configTab('设置');assert.ok(await evaluate(`document.querySelector('[aria-label="协议"]').textContent.includes('HTTP/3')`));pass('restart restores the selected HTTP/3 protocol in the native settings');console.log(JSON.stringify({passed,failed:0}));
  } else if (process.argv[2] === "protocol") {
    await protocolRequests(process.argv[3]);
  } else if (process.argv[2] === "settings" || process.argv[2] === "settings-restore") {
    await settingsRequests(process.argv[3],process.argv[2] === "settings-restore");
  } else if (process.argv[2] === "body-restore") {
    const definition=await openRecord(process.argv[3]);assert.equal(definition.http.body.kind,'json');assert.equal(definition.http.body.text.json,'{"fixed":true}');assert.equal(definition.http.body.formData.length,2);assert.ok(definition.http.body.file);assert.ok(definition.http.defaultHeaders.filter(row=>['accept','userAgent','requestId','acceptEncoding','connection'].includes(row.kind)).every(row=>!row.enabled));await configTab('请求体');await wait(`document.querySelector('.collection-body-editor .cm-content')?.textContent.includes('fixed')`);pass('restart restores body drafts, protected file selection and optional default-header switches');console.log(JSON.stringify({passed,failed:0}));
  } else if (process.argv[2] === "body-upload") {
    await largeUpload(process.argv[3]);
  } else if (process.argv[2] === "body") {
    await bodyRequests(process.argv[3]);
  } else if (process.argv[2] === "configuration-refresh") {
    const definition=await openRecord(process.argv[3]),root=definition.ancestors[0];await configTab('参数');await click('[aria-label="查看有效配置"]');await wait(`!!document.querySelector('.collection-effective-preview')`);
    await contextAction(root.id,'重命名');await text('.text-entry-dialog input',root.name+'-已改名');await click('.text-entry-dialog button[type=submit]');await wait(`!document.querySelector('.text-entry-dialog')&&document.querySelector('.collection-breadcrumb').textContent.includes('已改名')&&!document.querySelector('.collection-effective-preview')`);
    await click('[aria-label="查看有效配置"]');await wait(`document.querySelector('.collection-effective-preview')?.textContent.includes('已改名')`);pass('ancestor changes clear a stale preview and recomputation uses the new source');console.log(JSON.stringify({passed,failed:0}));
  } else if (process.argv[2] === "configuration-auth") {
    await configurationAuthTypes(process.argv[3]);
  } else if (process.argv[2] === "configuration-states") {
    await configurationStates(process.argv[3]);
  } else if (process.argv[2] === "configuration") {
    await configuration(process.argv[3]);
  } else if (process.argv[2] === "configuration-restore") {
    const definition=await openRecord(process.argv[3]);const effective=await command('previewApiCollectionConfiguration',[{nodeId:definition.node.id,expectedRevision:definition.node.revision,configuration:definition.configuration}]);
    assert.equal(effective.authorization.kind,'bearer');assert.ok(effective.authorization.hasSecret);assert.equal(effective.headers.find(row=>row.key==='Authorization').value,'••••');assert.deepEqual(effective.parameters.map(row=>row.value),['cn','en','fr']);assert.equal(effective.scripts.length,1);
    pass('restart restores protected credentials, inherited rows and the enabled script');console.log(JSON.stringify({passed,failed:0}));
  } else if (process.argv[2] === "clipboard") {
    const definition=await openRecord(process.argv[3]);
    await evaluate(`{window.__collectionClipboardFixture={original:navigator.clipboard.writeText,written:null};navigator.clipboard.writeText=async function(value){window.__collectionClipboardFixture.written=value;return window.__collectionClipboardFixture.original.call(this,value);};}`);
    try {
      await contextAction(definition.node.id,'复制 URL');
      await wait(`window.__collectionClipboardFixture.written!==null`);
      assert.equal(await evaluate(`window.__collectionClipboardFixture.written`),definition.url);
      pass('copy URL passes the exact saved URL to the native WebView clipboard API');
    } finally { await evaluate(`{navigator.clipboard.writeText=window.__collectionClipboardFixture.original;delete window.__collectionClipboardFixture;}`); }
    console.log(JSON.stringify({passed,failed:0}));
  } else if (process.argv[2] === "navigation") {
    await navigation(process.argv[3]);
  } else if (process.argv[2] === "navigation-restore") {
    const definition=await openRecord(process.argv[3]); assert.equal(definition.url,'http://localhost/saved-on-close-fixture'); assert.equal(definition.ancestors.length,1);
    const children=await command('listApiCollectionNodes',[{parentId:definition.node.collectionId,offset:0,limit:50}]); assert.equal(children.items.length,1); assert.equal(children.items[0].id,definition.node.id);
    pass('restart preserves moved parent, saved copy and subtree deletion'); console.log(JSON.stringify({passed,failed:0}));
  } else if (process.argv[2] === "states") {
    await states(process.argv[3]);
    console.log(JSON.stringify({passed,failed:0}));
  } else if (process.argv[2] === "shortcuts") {
    const original = await openRecord(process.argv[3]);
    await text(".collection-url-label input", "http://127.0.0.1:65534/keyboard-save-fixture");
    await evaluate(`document.querySelector('.collection-breadcrumb button').focus()`);
    await cdp("Input.dispatchKeyEvent", {type:"keyDown",key:"s",code:"KeyS",windowsVirtualKeyCode:83,modifiers:2});
    await cdp("Input.dispatchKeyEvent", {type:"keyUp",key:"s",code:"KeyS",windowsVirtualKeyCode:83,modifiers:2});
    await wait(`!document.querySelector('.collection-tab[data-selected=true] [aria-label=未保存]')`);
    assert.equal((await command("getApiCollectionDefinition", [original.node.id])).url, "http://127.0.0.1:65534/keyboard-save-fixture");
    pass("Ctrl+S saves when focus is in the breadcrumb toolbar");
    await text(".collection-url-label input", original.url);
    await click(".collection-breadcrumb button[aria-label=保存接口配置]");
    await wait(`!document.querySelector('.collection-tab[data-selected=true] [aria-label=未保存]')`);
    const status = await evaluate(`document.getElementById('bottom-status-bar-right-slot').textContent`);
    assert.match(status, /已保存/);
    assert.doesNotMatch(status, /集合配置|文件夹配置|\/api/);
    pass("the global status bar shows live save state without a page name");
    console.log(JSON.stringify({passed,failed:0}));
  } else if (process.argv[2] === "restore") {
    const request = await command("getApiCollectionDefinition", [process.argv[3]]);
    assert.equal(request.url, "http://127.0.0.1:65534/collection-fixture?q=中文");
    assert.equal(request.method, "POST");
    assert.equal(request.ancestors.length, 3);
    pass("native DPAPI-backed definition survives application restart");
    for (const ancestor of request.ancestors) {
      await wait(`[...document.querySelectorAll('.collection-tree-name')].some(element => element.textContent === ${literal(ancestor.name)})`);
      await expand(ancestor.name);
    }
    await wait(`[...document.querySelectorAll('.collection-tree-name')].some(element => element.textContent === ${literal(request.node.name)})`);
    await evaluate(`[...document.querySelectorAll('.collection-tree-name')].find(element => element.textContent === ${literal(request.node.name)}).click()`);
    await wait(`document.querySelector('.collection-url-label input')?.value === ${literal(request.url)}`);
    assert.equal(await evaluate(`document.querySelector('.collection-request-address [role=combobox]').textContent.trim()`), "POST");
    pass("the restored request reopens in its editor through the native tree");
    console.log(JSON.stringify({ passed, failed: 0 }));
  } else {
    const initialTabCount = await evaluate(`document.querySelectorAll('.collection-tab [role=tab]').length`);
    await evaluate(`{ for (const name of [...document.querySelectorAll('.collection-tree-name')].filter(element => element.textContent.startsWith('接口集合验收-'))) { const row=name.closest('.ant-tree-treenode'); if(row.getAttribute('aria-expanded')==='true') row.querySelector('.ant-tree-switcher').click(); } }`);
    const rootName = `接口集合验收-${Date.now()}`;
    await click(".collection-sidebar-tools button");
    await createFromDialog(rootName);
    pass("collection is created through the real dialog and opens its own tab");
    await contextCreate(rootName, "folder", "一级文件夹");
    await expand(rootName);
    await wait(`[...document.querySelectorAll('.collection-tree-name')].some(element => element.textContent === '一级文件夹')`);
    await contextCreate("一级文件夹", "folder", "二级文件夹");
    await expand("一级文件夹");
    await wait(`[...document.querySelectorAll('.collection-tree-name')].some(element => element.textContent === '二级文件夹')`);
    await contextCreate("二级文件夹", "http", "持久化请求");
    await expand("二级文件夹");
    await wait(`[...document.querySelectorAll('.collection-tree-name')].some(element => element.textContent === '持久化请求')`);
    pass("nested folders and an HTTP definition are created through context menus");
    assert.equal(await evaluate(`document.querySelectorAll('.collection-tab [role=tab]').length`), initialTabCount + 4);
    await evaluate(`[...document.querySelectorAll('.collection-tree-name')].find(element => element.textContent === '持久化请求').click()`);
    assert.equal(await evaluate(`document.querySelectorAll('.collection-tab [role=tab]').length`), initialTabCount + 4);
    assert.ok(await evaluate(`document.querySelector('.collection-breadcrumb').textContent.includes('一级文件夹 / 二级文件夹 / 持久化请求')`));
    pass("tabs deduplicate and the request breadcrumb keeps all ancestors");
    await text(".collection-url-label input", "http://127.0.0.1:65534/collection-fixture?q=中文");
    await click(".collection-request-address [role=combobox]");
    await wait(`[...document.querySelectorAll('[role=option]')].some(element => element.textContent === 'POST')`);
    await evaluate(`[...document.querySelectorAll('[role=option]')].find(element => element.textContent === 'POST').click()`);
    await click(".collection-breadcrumb button[aria-label=保存接口配置]");
    await wait(`document.querySelector('.collection-breadcrumb button[aria-label=保存接口配置]').disabled && !document.querySelector('.collection-tab[data-selected=true] [aria-label=未保存]')`);
    const root = (await command("listApiCollectionNodes", [{ parentId: null, offset: 0, limit: 100 }])).items.find(item => item.name === rootName);
    const folder1 = (await command("listApiCollectionNodes", [{ parentId: root.id, offset: 0, limit: 50 }])).items[0];
    const folder2 = (await command("listApiCollectionNodes", [{ parentId: folder1.id, offset: 0, limit: 50 }])).items[0];
    const request = (await command("listApiCollectionNodes", [{ parentId: folder2.id, offset: 0, limit: 50 }])).items[0];
    const saved = await command("getApiCollectionDefinition", [request.id]);
    assert.equal(saved.method, "POST");
    assert.equal(saved.url, "http://127.0.0.1:65534/collection-fixture?q=中文");
    pass("method and Unicode URL save through the native generated IPC contract");
    await text(".collection-url-label input", "http://localhost/unsaved-fixture");
    await click('.collection-tab[data-selected=true] button[aria-label^="关闭 "]');
    await wait(`!!document.querySelector('.collection-close-dialog')`);
    const cancel = await evaluate(`[...document.querySelectorAll('.collection-close-dialog button')].find(button => button.textContent.trim() === '取消')?.click(); !!document.querySelector('.collection-url-label input')`);
    assert.ok(cancel);
    await wait(`!document.querySelector('.collection-close-dialog')`);
    assert.equal(await evaluate(`document.querySelector('.collection-url-label input').value`), "http://localhost/unsaved-fixture");
    pass("closing an unsaved tab requires confirmation and cancellation preserves the draft");
    await text(".collection-url-label input", saved.url);
    const theme = await evaluate(`(async () => (await import('/src/stores/ui-store.ts')).useUiStore.getState().theme)()`);
    for (const selected of ["light", "dark", "system"]) {
      await evaluate(`(async () => (await import('/src/stores/ui-store.ts')).useUiStore.getState().setTheme(${literal(selected)}))()`);
      await delay(120);
      const colors = await evaluate(`{ const root = document.querySelector('.api-collections'); const probe = document.createElement('span'); probe.style.backgroundColor = 'var(--split-pane-content-background)'; root.append(probe); const expected = getComputedStyle(probe).backgroundColor; probe.remove(); ({actual:getComputedStyle(root).backgroundColor,expected}); }`);
      assert.equal(colors.actual, colors.expected);
      pass(`${selected} uses the resolved split-pane surface`);
    }
    await evaluate(`(async () => (await import('/src/stores/ui-store.ts')).useUiStore.getState().setTheme(${literal(theme)}))()`);
    assert.equal(await evaluate(`!!document.querySelector('.api-collections #bottom-status-bar')`), false);
    console.log(JSON.stringify({ passed, failed: 0, fixture: { rootId: root.id, rootName, requestId: request.id } }));
  }
} catch (error) {
  if (['script','states','load'].includes(process.argv[2])) {
    try { console.log(JSON.stringify({diagnostic:await evaluate(`({origin:performance.timeOrigin,changes:window.__p9TabChanges??null,clicks:window.__p9Clicks??null,workspace:!!document.querySelector('.api-collections'),alerts:document.querySelectorAll('[role=alertdialog]').length})`),runtimeOrigin})); } catch { /* The native process may already have exited. */ }
  }
  throw error;
} finally {
  if (['script','states','load'].includes(process.argv[2])) await evaluate(`{window.__p9Unsubscribe?.();document.removeEventListener('pointerdown',window.__p9Click,true);document.removeEventListener('click',window.__p9Click,true);delete window.__p9Click;delete window.__p9Clicks;delete window.__p9Unsubscribe;delete window.__p9TabChanges;}`).catch(()=>undefined);
  for (const value of pending.values()) { clearTimeout(value.timeout); value.reject(new Error("CDP session closed")); }
  pending.clear();
  socket.close();
}
