// Runs with Windows Node against the native app started by DeveloperToolbox-Dev.cmd.
// Only fixture collection records are created; results go to stdout, not report files.
import assert from "node:assert/strict";

const endpoint = "http://127.0.0.1:9222";
const pages = await fetch(`${endpoint}/json/list`).then(response => response.json());
const page = pages.find(item => item.type === "page" && item.url.startsWith("http://127.0.0.1:1420"));
assert.ok(page, "native toolbox page is available");
const socket = new WebSocket(page.webSocketDebuggerUrl);
await new Promise((resolve, reject) => { socket.addEventListener("open", resolve, { once: true }); socket.addEventListener("error", reject, { once: true }); });
let sequence = 0;
const pending = new Map();
socket.addEventListener("message", event => {
  const message = JSON.parse(event.data);
  const request = pending.get(message.id);
  if (!request) return;
  pending.delete(message.id);
  clearTimeout(request.timeout);
  if (message.error) request.reject(new Error(message.error.message));
  else request.resolve(message.result);
});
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
async function wait(expression) {
  const deadline = Date.now() + 12_000;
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
  await evaluate(`(async () => { const {useWorkspaceTabsStore} = await import('/src/stores/workspace-tabs-store.ts'); useWorkspaceTabsStore.getState().openTab('/api'); })()`);
  await wait(`[...document.querySelectorAll('button')].some(element => element.textContent.trim() === '接口' && !element.closest('.api-capture'))`);
  await evaluate(`[...document.querySelectorAll('button')].find(element => element.textContent.trim() === '接口' && !element.closest('.api-capture')).click()`);
  await wait(`!!document.querySelector('.capture-collection')`);
  await click(".capture-collection");
  await wait(`!!document.querySelector('.collection-sidebar-tools button')`);
}
async function createFromDialog(name) {
  await wait(`!!document.querySelector('.text-entry-dialog input')`);
  await text(".text-entry-dialog input", name);
  await click(".text-entry-dialog button[type=submit]");
  await wait(`!document.querySelector('.text-entry-dialog') && document.querySelector('.collection-tab[data-selected=true] [role=tab]')?.textContent.includes(${literal(name)})`);
}
async function contextCreate(parentName, kind, name) {
  const found = await evaluate(`{ const name = [...document.querySelectorAll('.collection-tree-name')].find(element => element.textContent === ${literal(parentName)}); if (!name) false; else { const title = name.closest('.collection-tree-title'); const box = title.getBoundingClientRect(); title.dispatchEvent(new MouseEvent('contextmenu', {bubbles:true,cancelable:true,button:2,clientX:box.x+20,clientY:box.y+10})); true; } }`);
  assert.ok(found, "parent visible in the real tree");
  const label = kind === "folder" ? "新建文件夹" : kind === "http" ? "新建 HTTP" : "新建 WebSocket";
  await wait(`[...document.querySelectorAll('[role=menuitem]')].some(item => item.textContent.includes(${literal(label)}))`);
  await evaluate(`[...document.querySelectorAll('[role=menuitem]')].find(item => item.textContent.includes(${literal(label)})).click()`);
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
  pass("the selected tab scrolls into view when the tab strip overflows");
  const original = await evaluate(`(async()=>(await import('/src/stores/ui-store.ts')).useUiStore.getState().theme)()`);
  try {
    for (const theme of ["light", "dark", "system"]) {
      await evaluate(`(async()=>(await import('/src/stores/ui-store.ts')).useUiStore.getState().setTheme(${literal(theme)}))()`);
      await delay(150);
      await evaluate(`document.querySelector('.collection-url-label input').focus()`);
      assert.ok(await evaluate(`{const e=document.querySelector('.collection-url-label input');e.matches(':focus-visible')&&parseFloat(getComputedStyle(e).outlineWidth)>0;}`));
      pass(`${theme} input keeps a visible keyboard focus ring`);
      const save = ".collection-definition-form button[type=submit]";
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
      const normal = ".collection-sidebar .ant-tree-node-content-wrapper:not(.ant-tree-node-selected)";
      await point(normal);
      await delay(200);
      assert.ok(await evaluate(`{const e=document.querySelector(${literal(normal)});const probe=document.createElement('span');probe.style.backgroundColor='var(--split-pane-item-hover)';e.append(probe);const expected=getComputedStyle(probe).backgroundColor;probe.remove();getComputedStyle(e).backgroundColor===expected;}`));
      pass(`${theme} unselected row uses the semantic hover surface`);
    }
  } finally {
    await evaluate(`(async()=>(await import('/src/stores/ui-store.ts')).useUiStore.getState().setTheme(${literal(original)}))()`);
  }
}
let passed = 0;
function pass(message) { passed++; console.log(`PASS ${message}`); }
try {
  await navigate();
  if (process.argv[2] === "states") {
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
    await click(".collection-definition-form button[type=submit]");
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
    await click(".collection-definition-form button[type=submit]");
    await wait(`document.querySelector('.collection-definition-form button[type=submit]').disabled && !document.querySelector('.collection-tab[data-selected=true] [aria-label=未保存]')`);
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
    await wait(`!!document.querySelector('.confirm-dialog, [role=alertdialog]')`);
    const cancel = await evaluate(`[...document.querySelectorAll('[role=alertdialog] button')].find(button => button.textContent.trim() === '取消')?.click(); !!document.querySelector('.collection-url-label input')`);
    assert.ok(cancel);
    await wait(`!document.querySelector('[role=alertdialog]')`);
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
} finally {
  for (const value of pending.values()) { clearTimeout(value.timeout); value.reject(new Error("CDP session closed")); }
  pending.clear();
  socket.close();
}
