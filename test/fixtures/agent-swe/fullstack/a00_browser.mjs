import { writeFile } from 'node:fs/promises';
import assert from 'node:assert/strict';

const port = 9222;
const app = 'http://127.0.0.1:5173';
const marker = '桌面验收 · 前台提交';
const pause = ms => new Promise(resolve => setTimeout(resolve, ms));
let target;
for (let attempt = 0; attempt < 45 && !target; attempt++) {
  try {
    const tabs = await fetch(`http://127.0.0.1:${port}/json/list`).then(response => response.json());
    target = tabs.find(tab => tab.type === 'page');
  } catch {
    await pause(150);
  }
}
assert.ok(target, 'isolated Chromium tab');
const socket = new WebSocket(target.webSocketDebuggerUrl);
await new Promise((resolve, reject) => {
  socket.addEventListener('open', resolve, { once: true });
  socket.addEventListener('error', reject, { once: true });
});
const pending = new Map();
const crashes = [];
let messageId = 0;
socket.addEventListener('message', event => {
  const frame = JSON.parse(event.data);
  if (frame.method === 'Runtime.exceptionThrown') crashes.push(frame.params.exceptionDetails.text);
  if (frame.id && pending.has(frame.id)) {
    const { resolve, reject, timer } = pending.get(frame.id);
    pending.delete(frame.id);
    clearTimeout(timer);
    if (frame.error) reject(new Error(frame.error.message));
    else resolve(frame.result);
  }
});
function command(method, params = {}) {
  const id = ++messageId;
  return new Promise((resolve, reject) => {
    const timer = setTimeout(() => { pending.delete(id); reject(new Error(`CDP timeout: ${method}`)); }, 8000);
    pending.set(id, { resolve, reject, timer });
    socket.send(JSON.stringify({ id, method, params }));
  });
}
async function page(expression) {
  const result = await command('Runtime.evaluate', { expression, returnByValue: true });
  return result.result?.value;
}
async function until(expression, label = expression) {
  const deadline = Date.now() + 6500;
  while (Date.now() < deadline) {
    const value = await page(expression);
    if (value) return value;
    await pause(100);
  }
  throw new Error(`Missing ${label}: ${(await page('document.body?.innerText'))?.slice(-850)}`);
}
function textIn(selector, label) {
  return `[...document.querySelectorAll(${JSON.stringify(selector)})].find(e => e.textContent.trim() === ${JSON.stringify(label)})`;
}
async function click(selector, label) {
  const choice = label === undefined ? `document.querySelector(${JSON.stringify(selector)})` : textIn(selector, label);
  await until(`Boolean(${choice}) && !(${choice}).disabled`, label ?? selector);
  const position = await page(`(() => {
    const element = (${choice});
    element.scrollIntoView({ block: 'center' });
    const area = element.getBoundingClientRect();
    return { x: area.x + area.width / 2, y: area.y + area.height / 2 };
  })()`);
  await command('Input.dispatchMouseEvent', { type: 'mousePressed', button: 'left', clickCount: 1, ...position });
  await command('Input.dispatchMouseEvent', { type: 'mouseReleased', button: 'left', clickCount: 1, ...position });
}
async function fill(selector, value) {
  await until(`Boolean(document.querySelector(${JSON.stringify(selector)}))`);
  await page(`(() => {
    const el = document.querySelector(${JSON.stringify(selector)});
    const setter = Object.getOwnPropertyDescriptor(Object.getPrototypeOf(el), 'value').set;
    setter.call(el, ${JSON.stringify(value)});
    el.dispatchEvent(new Event('input', { bubbles: true }));
    el.dispatchEvent(new Event('change', { bubbles: true }));
  })()`);
}
async function signIn(name, password, expected = true) {
  await click('.session button', '登录');
  await fill('dialog [name="username"]', name);
  await fill('dialog [name="password"]', password);
  await click('dialog form button.primary', '登录');
  if (expected) await until('!document.querySelector("dialog[open]") && Boolean(document.querySelector(".identity"))', 'signed-in identity');
  else await until('Boolean(document.querySelector("dialog [role=alert]"))', 'wrong password feedback');
}
async function signOut() {
  await click('.session button', '退出');
  await until('!document.querySelector(".identity")');
}
async function escapeDialog(launcher) {
  await until('Boolean(document.querySelector("dialog[open]"))');
  await command('Input.dispatchKeyEvent', { type: 'keyDown', key: 'Escape', code: 'Escape', windowsVirtualKeyCode: 27 });
  await command('Input.dispatchKeyEvent', { type: 'keyUp', key: 'Escape', code: 'Escape', windowsVirtualKeyCode: 27 });
  await until(`!document.querySelector("dialog[open]") && document.activeElement?.textContent.trim() === ${JSON.stringify(launcher)}`,
    'dialog closes and restores focus to ' + launcher);
}
const screenshots = [];
const desktopLayouts = {};
async function screenshot(name, width, height) {
  await command('Emulation.setDeviceMetricsOverride', { width, height, deviceScaleFactor: 1, mobile: false });
  await pause(150);
  assert.equal(await page('document.documentElement.scrollWidth <= window.innerWidth'), true, 'unexpected horizontal page overflow');
  const image = await command('Page.captureScreenshot', { format: 'png', fromSurface: true });
  await writeFile(`/tmp/${name}`, Buffer.from(image.data, 'base64'));
  screenshots.push(name);
  if (name === 'catalog-1440.png') return;
  const facts = await page(`(() => {
    const table = document.querySelector('.table-wrap');
    const owner = document.querySelector('.admin-layout');
    const navigation = owner?.querySelector('aside')?.getBoundingClientRect();
    const panel = owner?.querySelector('.admin-panel')?.getBoundingClientRect();
    const cell = table?.querySelector('td');
    return { table: Math.round(table?.getBoundingClientRect().width || 0),
      padding: cell ? parseFloat(getComputedStyle(cell).paddingInlineStart) : 0,
      sidebarLayout: Boolean(navigation && panel && panel.left > navigation.right && Math.abs(panel.top - navigation.top) < 5) };
  })()`);
  assert.ok(facts.table >= 720 && facts.padding >= 10, `readable desktop table in ${name}`);
  if (name === 'admin-1440.png') assert.ok(facts.sidebarLayout, 'administration content sits beside its sidebar');
  desktopLayouts[name] = facts;
}
const moduleLabels = ['账号角色', '设备分类', '开放时段', '预约审批', '借还管理', '审计'];
try {
  await command('Page.enable');
  await command('Runtime.enable');
  await command('Network.enable');
  await command('Emulation.setDeviceMetricsOverride', { width: 1440, height: 900, deviceScaleFactor: 1, mobile: false });
  await command('Page.navigate', { url: app });
  await until('Boolean(document.querySelector("article.device-card svg"))', 'catalog SVG');
  await screenshot('catalog-1440.png', 1440, 900);
  await click('.session button', '登录');
  await escapeDialog('登录');
  await signIn('demo', 'incorrect', false);
  assert.equal(await page('document.querySelector("dialog [name=username]").value'), 'demo');
  await fill('dialog [name="password"]', 'Demo123!');
  await click('dialog form button.primary', '登录');
  await until('Boolean(document.querySelector(".identity"))');
  assert.equal(await page(`Boolean(document.querySelector(${JSON.stringify('.topnav [href="#admin"]')}))`), false);
  await click('article.device-card .link-btn');
  await escapeDialog('查看时段');
  await click('article.device-card .link-btn');
  await until('Boolean(document.querySelector("dialog input[name=slot]:not(:disabled)"))');
  await click('dialog input[name=slot]:not(:disabled)');
  await fill('dialog textarea', marker);
  await click('dialog form button.primary', '提交预约');
  await until('!document.querySelector("dialog[open]")');
  await click('.topnav a', '我的预约');
  const booking = `[...document.querySelectorAll('tbody tr')].find(tr => tr.textContent.includes(${JSON.stringify(marker)}))`;
  const id = await until(`(${booking})?.querySelector('small')?.textContent?.match(/[0-9]+/)?.[0]`, 'reservation ID in the user list');
  await screenshot('reservations-1280.png', 1280, 800);
  await signOut();
  await signIn('admin', 'Synthetic-Reservation-47!');
  await click('.topnav a', '管理后台');
  for (const label of moduleLabels) {
    await click('nav[aria-label="后台模块"] button', label);
    await until(`Boolean(${textIn('.admin-panel h1', label)})`, `admin module ${label}`);
  }
  await click('nav[aria-label="后台模块"] button', '预约审批');
  await until(`Boolean(${booking})`);
  assert.equal(await page(`([...(${booking}).querySelectorAll('button')].find(b => b.textContent.trim() === '通过')).click(); true`), true);
  await click('dialog form button.primary', '确认');
  await until(`(${booking})?.textContent.includes('已通过')`);
  await screenshot('admin-1440.png', 1440, 900);
  await click('nav[aria-label="后台模块"] button', '借还管理');
  for (const label of ['登记借出', '登记归还']) {
    const action = `[...document.querySelectorAll('tbody tr')].find(r => [...r.querySelectorAll('small')].some(t => t.textContent.trim() === '#${id}'))`;
    const button = `([...(${action})?.querySelectorAll('button') ?? []].find(b => b.textContent.trim() === '${label}'))`;
    await until(`Boolean(${button})`, label);
    await page(`${button}.click()`);
  }
  await signOut();
  await signIn('demo', 'Demo123!');
  await click('.topnav a', '我的预约');
  await command('Page.reload', { ignoreCache: true });
  await until(`(${booking})?.textContent.includes('已归还')`, 'returned state read back by the original user after reload');
  await command('Network.setBlockedURLs', { urls: [`${app}/api/devices*`] });
  await click('.topnav a', '设备目录');
  await until('location.hash === "#catalog" && Boolean(document.querySelector(".listing"))', 'catalog route after navigation');
  await until('Boolean(document.querySelector(".listing [role=alert]"))', 'API failure remains distinct from an empty catalog');
  await command('Network.setBlockedURLs', { urls: [] });
  assert.deepEqual(crashes, []);
  console.log(JSON.stringify({ screenshots, desktopLayouts, moduleLabels, reservationId: id, focusRestored: true,
    wrongPasswordPreservedInputs: true, networkFailureVisible: true, returnedAfterRefresh: true }));
} catch (error) {
  console.log(JSON.stringify({ screenshots, failure: String(error.message ?? error) }));
} finally {
  socket.close();
}
