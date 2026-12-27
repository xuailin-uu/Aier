// Called only from the supervised run.mjs against a fresh, disposable profile.
import { createServer } from 'node:http';

function assertRun(args, expected) {
  if (process.platform !== 'win32' || args.permit !== '--private-desktop' ||
      !args.fresh || args.r.profile !== 'fresh' || args.mode !== expected) {
    throw Error('Requires the fresh isolated Windows fixture');
  }
}
async function installSchedule() {
  const key = 'developer-toolbox.schedule.v1';
  if (location.origin !== 'http://127.0.0.1:1439' || localStorage.getItem(key) !== null ||
      localStorage.getItem(key + '.source') !== null || document.querySelector('.planner-page')) {
    throw Error('Schedule fixture requires an unused profile');
  }
  const id = crypto.randomUUID();
  const now = new Date();
  const date = [now.getFullYear(), String(now.getMonth()+1).padStart(2,'0'),String(now.getDate()).padStart(2,'0')].join('-');
  localStorage.setItem(key, JSON.stringify({version:1,data:{
    groups:[{id:'fixture-group',name:'隔离日程',color:'var(--decorative-blue)',pin:false}],
    items:[{id,title:'FixtureOriginal',group:'fixture-group',body:'',priority:0,parent:'',pin:true,task:true,
      start:date,end:date,all:true,from:'09:00',to:'10:00',color:'',
      repeat:{freq:'',step:1,days:[],end:'never',until:'',count:10},done:[],skip:[],doing:[]}],trash:[]
  }}));
  window.__b56 = 'schedule';
  return id;
}

function editField(selector, value) {
  const input = document.querySelector(selector);
  if (!input || input.disabled || !(input instanceof HTMLInputElement)) throw Error('Fixture input unavailable');
  input.focus();
  Object.getOwnPropertyDescriptor(HTMLInputElement.prototype, 'value').set.call(input,value);
  input.dispatchEvent(new InputEvent('input',{bubbles:true,inputType:'insertText',data:value}));
  input.dispatchEvent(new Event('change',{bubbles:true}));
  input.blur();
}

function scheduleInspect(id) {
  const stored = JSON.parse(localStorage.getItem('developer-toolbox.schedule.v1'));
  const items = stored.data.items;
  const initial = items.find(item => item.id === id);
  const raw = localStorage.getItem('toolbox:workspace-resume-v2') ?? '';
  return {
    editor: !!document.querySelector('.planner-modal .titleInput'),
    retained: window.__b56 === 'schedule' && !window.__toolboxResumeGeneration,
    restoredMain: !!window.__toolboxResumeGeneration && !window.__b56,
    original: initial?.title === 'FixtureOriginal',
    title: document.querySelector('.planner-modal .titleInput')?.value === 'FixtureDraft',
    child: document.querySelector('.planner-modal [aria-label="子任务标题"]')?.value === 'FixtureChild',
    handoff: !!(raw && JSON.parse(raw).handoff),
    safe: !raw.includes('FixtureDraft') && !raw.includes('FixtureChild'),
    saved: initial?.title === 'FixtureDraft' && items.length === 2 &&
      items.filter(item => item.parent === id && item.title === 'FixtureChild').length === 1,
    count: items.length,
    writes: window.__b56Writes,
  };
}

export async function scheduleScenario(args) {
  assertRun(args,'schedule');
  return verifySchedule(args);
}

export async function mixedSchedule(args) {
  assertRun(args,'mixed');
  return verifySchedule(args);
}

async function verifySchedule(args) {
  const {call,until,delay,nav,hide,restore,state,mark,r,holdMs=126000} = args;
  const legacy = r.variant === 'before';
  const id = await call(installSchedule);
  await nav('/schedule');
  await until(() => call(id => {
    const field = document.querySelector('[data-entry="'+id+'"] .rowName');
    if (!field) return false;
    field.click();
    return true;
  },id),8000,'isolated pinned event');
  await until(() => call(() => !!document.querySelector('.planner-modal .titleInput')),5000,'schedule modal');
  await call(editField,'.planner-modal .titleInput','FixtureDraft');
  await call(editField,'.planner-modal [aria-label="子任务标题"]','FixtureChild');
  await delay(300);
  const check = async (tag) => {
    const value = await call(scheduleInspect,id);
    r.checks.push({tag:'b5-'+tag,...value});
    return value;
  };
  const before = await check('draft');
  if (!before.title || !before.child || !before.original || before.count !== 1) throw Error('Edit fixture was not isolated');
  await state('schedule-open-editor');
  await hide();
  const assertLegacy = result => {
    if (!result.retained || !result.editor || !result.title || !result.child || !result.original ||
        !result.safe || result.handoff || result.count !== 1) throw Error('Legacy schedule lost its live draft or wrote early');
  };
  if (legacy) {
    assertLegacy(await check('legacy-hidden'));
    await mark('schedule-retained');
  } else {
    await until(async () => (await call(scheduleInspect,id)).handoff,5500,'schedule handoff receipt');
    const hidden = await check('hidden');
    if (!hidden.safe || !hidden.original || hidden.editor || hidden.count !== 1) throw Error('Schedule release was not safe');
    await mark('schedule-transferred');
  }
  await delay(holdMs);
  if (legacy) assertLegacy(await check('legacy-before-restore'));
  await restore();
  await until(async () => {
    const value = await call(scheduleInspect,id);
    return value.title && value.child && !value.handoff;
  },9500,'schedule draft after restoration');
  const after = await check('restored');
  if (legacy) assertLegacy(after);
  else if (!after.original || !after.safe || after.count !== 1 || (holdMs >= 120000 && !after.restoredMain)) {
    throw Error('Schedule reconstruction changed original or skipped main recreation');
  }
  await call(() => {
    const save = document.querySelector('.planner-modal button[type=submit]');
    if (!save || save.disabled || save.textContent.trim() !== '保存') throw Error('Missing enabled schedule save');
    window.__b56Writes = 0;
    const write = Storage.prototype.setItem;
    Storage.prototype.setItem = function(key, value) {
      if (this === localStorage && key === 'developer-toolbox.schedule.v1') window.__b56Writes++;
      return write.call(this,key,value);
    };
    try { save.click(); } finally { Storage.prototype.setItem = write; }
  });
  await until(async () => (await call(scheduleInspect,id)).saved,5500,'one explicit schedule save');
  await nav('/overview');
  await nav('/schedule');
  const saved = await check('saved');
  if (!saved.saved || saved.editor || saved.writes !== 1) throw Error('Unexpected schedule save or duplicated child');
  await state('schedule-verified');
}

async function installProvider(url,legacy) {
  if (location.origin !== 'http://127.0.0.1:1439' || !/^http:\/\/127\.0\.0\.1:\d+\/v1$/.test(url)) {
    throw Error('Only the local operation fixture is allowed');
  }
  const file = performance.getEntriesByType('resource').find(x => x.name.includes('/assets/bindings-'));
  const module = file && await import(file.name);
  const commands = window.__gateCommands ?? (module && Object.values(module).find(v =>
    v && typeof v === 'object' && typeof v.createAiProvider === 'function'));
  if (!commands || typeof commands[legacy ? 'testAiModel' : 'startSettingsOperation'] !== 'function') {
    throw Error('Missing generated settings commands');
  }
  const data = async promise => {
    const result = await promise;
    if (result.status !== 'ok') throw Error(result.error.code);
    return result.data;
  };
  if ((await data(commands.listAiProviders())).length || (await data(commands.listAiModels())).length) {
    throw Error('Refusing to touch existing providers, credentials or models');
  }
  const provider = await data(commands.createAiProvider({
    name:'Local fixture', icon:null, baseUrl:url, apiFormat:'chatCompletions',
    apiKey:'fixture-only',modelIds:['fixture-model'],
  }));
  const models = await data(commands.listAiModels());
  if (models.length !== 1 || models[0].providerId !== provider.id || models[0].modelId !== 'fixture-model') {
    throw Error('Unexpected model ownership');
  }
  // Observe the real generated command in the disposable fixture. Never
  // record the payload, token or host error text, and preserve rejection.
  window.__b56 = 'operation';
  if (legacy) return;
  window.__b56Receipt = 'pending';
  const store = commands.storeViewHandoff;
  if (typeof store !== 'function' || Object.isFrozen(commands)) return;
  commands.storeViewHandoff = async (...args) => {
    try {
      const result = await store(...args);
      window.__b56Receipt = result.status === 'ok' ? 'ok' : 'rejected';
      return result;
    } catch (error) {
      window.__b56Receipt = String(error).includes('unknown field') ? 'schema-mismatch' : 'transport-error';
      throw error;
    }
  };
}
export function operationInspect() {
  const panel = document.querySelector('.model-test-progress');
  const raw = localStorage.getItem('toolbox:workspace-resume-v2') ?? '';
  return {
    progress: !!panel,
    retained: window.__b56 === 'operation' && !window.__toolboxResumeGeneration,
    running: !!panel?.textContent.includes('模型测试进度') && panel.querySelector('progress')?.value === 0,
    completed: !!panel?.textContent.includes('模型测试完成') && panel.querySelector('progress')?.value === 1,
    receipt: window.__b56Receipt ?? null,
    restoredMain: !!window.__toolboxResumeGeneration && !window.__b56,
    handoff: !!(raw && JSON.parse(raw).handoff),
    safe: !raw.includes('fixture-only') && !raw.includes('fixture-model') && !raw.includes('127.0.0.1'),
    success: !!panel?.querySelector('[data-test-status=success]') && panel.textContent.includes('模型测试完成'),
  };
}

export async function settingsScenario(args) {
  assertRun(args,'operation');
  const {call,until,delay,nav,hide,restore,state,mark,r,holdMs=126000} = args;
  let requests = 0, probes = 0, matches = 0, finished = 0, unexpected = 0;
  const timers = new Set();
  const server = createServer(async (request,response) => {
    let body = '';
    for await (const part of request) body += part;
    // The desktop service monitor periodically checks open loopback ports
    // via GET /. It cannot stand in for a model request or consume its slot.
    if (request.method === 'GET' && request.url === '/' && !body && !request.headers.authorization &&
        request.headers['user-agent'] === 'Aier/port-probe') {
      probes++;
      response.writeHead(400).end();
      return;
    }
    requests++;
    let value;
    try { value = JSON.parse(body); } catch { value = null; }
    if (request.method !== 'POST' || request.url !== '/v1/chat/completions' ||
        value?.model !== 'fixture-model' || value?.stream !== true) {
      unexpected++;
      response.writeHead(400).end();
      return;
    }
    matches++;
    const timer = setTimeout(() => {
      timers.delete(timer);
      response.writeHead(200, {'Content-Type':'text/event-stream',Connection:'close'});
      response.end('data: {"choices":[{"delta":{"content":"OK"},"finish_reason":"stop"}]}\n\ndata: [DONE]\n\n');
      finished++;
    },2350);
    timers.add(timer);
  });
  await new Promise((resolve,reject) => {
    server.once('error',reject);
    server.listen(0,'127.0.0.1',resolve);
  });
  try {
    const address = server.address();
    const legacy = r.variant === 'before';
    await call(installProvider,'http://127.0.0.1:'+address.port+'/v1',legacy);
    await nav('/settings/appearance');
    await nav('/settings/ai/models');
    await until(() => call(() => {
      const button = [...document.querySelectorAll('.ai-settings--model-pool button')].find(item =>
        item.textContent.includes('测试所选模型') && item.textContent.includes('(1)') && !item.disabled);
      if (!button) return false;
      button.click();
      return true;
    }),7500,'only fixture model selected');
    await until(() => matches === 1,3500,'single loopback request');
    await mark('operation-started');
    await hide();
    const initial = await call(operationInspect);
    r.checks.push({tag:'b6-first-observation',requests,probes,unexpected,matches,finished,...initial});
    const assertLegacy = value => {
      if (!value.retained || !value.progress || !value.safe || value.handoff ||
          unexpected || requests !== 1 || matches !== 1) throw Error('Legacy operation lost its active owner or request');
    };
    if (legacy) {
      assertLegacy(initial);
      if (finished || !initial.running) throw Error('Legacy operation was not pending while hiding');
    } else {
      if (!initial.safe || initial.progress) throw Error('Sensitive or live view while hidden');
      if (!initial.handoff) {
        await until(async () => (await call(operationInspect)).handoff,5500,'operation handoff receipt');
      }
      const hidden = await call(operationInspect);
      r.checks.push({tag:'b6-hidden',requests,probes,unexpected,matches,finished,...hidden});
      if (!hidden.safe || hidden.progress || !hidden.handoff) throw Error('Operation transfer missing');
    }
    await until(() => finished === 1,4500,'loopback completion while hidden');
    await delay(holdMs);
    if (legacy) {
      const value = await call(operationInspect);
      r.checks.push({tag:'b6-legacy-before-restore',requests,probes,unexpected,matches,finished,...value});
      assertLegacy(value);
      if (!value.completed || finished !== 1) throw Error('Legacy model test did not finish in its hidden window');
    }
    await restore();
    await until(async () => (await call(operationInspect)).success,10000,'completed model batch');
    const final = await call(operationInspect);
    r.checks.push({tag:'b6-complete',requests,probes,unexpected,matches,finished,...final});
    if (unexpected || requests !== 1 || matches !== 1 || finished !== 1) throw Error('Unexpected or repeated model request');
    if (!final.safe || final.handoff) throw Error('Unsafe or unconsumed session metadata');
    if (legacy) assertLegacy(final);
    else if (holdMs >= 120000 && !final.restoredMain) throw Error('Main window was retained beyond hibernation');
    await state('settings-operation-verified');
  } finally {
    for (const timer of timers) clearTimeout(timer);
    await new Promise(resolve => { server.close(resolve); server.closeAllConnections(); });
  }
}
