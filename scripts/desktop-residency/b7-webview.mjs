// Only the D-drive isolated desktop harness calls this entry point. The same
// process hosts a real Agent, PTY, SQLite transaction, editable file and API.
import { dirname, join } from 'node:path';
import { fileURLToPath } from 'node:url';
import { existsSync, mkdirSync, readFileSync, realpathSync, writeFileSync } from 'node:fs';
import { openFixture as openModel } from './b1-webview.mjs';
import { installProbe as installTerminal } from './b2-webview.mjs';
import { startMixedDatabase } from './b3-webview.mjs';
import { startMixedApi } from './b4-webview.mjs';
import { mixedSchedule, operationInspect } from './b56-webview.mjs';

const base=dirname(fileURLToPath(import.meta.url));
const original='B7-original-on-disk', modified='B7-unsaved-until-approved', name='b7-edit.txt';
const isSame=(a,b)=>a.toLowerCase()===b.toLowerCase();
function check(value,message){if(!value)throw Error(message);}
function prepare(args) {
  const {r}=args;
  check(process.platform==='win32' && args.permit==='--private-desktop' && args.mode==='mixed' &&
    args.fresh && r.profile==='fresh' && r.mode==='mixed' && r.loopback===true &&
    /^[a-zA-Z0-9-]+$/.test(r.label) && r.label.startsWith(r.variant+'-mixed-') &&
    /^D:\\DeveloperToolbox\\residency-[0-9]{8}-[0-9]{4}$/i.test(base),'Requires supervised local mixed fixture');
  const profile=join(base,'isolated',r.label);
  check(isSame(realpathSync.native(profile),profile),'Profile directory redirected');
  const folder=join(profile,'b7-files');
  check(!existsSync(folder),'Refusing to reuse a file fixture');
  mkdirSync(folder);
  const path=join(folder,name);
  writeFileSync(path,original,{flag:'wx'});
  const disk=()=>isSame(realpathSync.native(path),path) ? readFileSync(path,'utf8') : null;
  check(disk()===original,'Text fixture missing');
  return {folder,path,disk};
}
async function button(args,selector,text) {
  await args.until(()=>args.call((selector,text)=>{
    const node=[...document.querySelectorAll(selector)].find(el=>!el.disabled && el.getBoundingClientRect().width>0 &&
      (!text || el.textContent.trim()===text));
    if(!node)return false;
    node.click();
    return true;
  },selector,text),8500,'mixed button '+selector);
}

async function installFile(folder,path,modified) {
  if(location.origin!=='http://127.0.0.1:1439' || window.__b7file ||
    !/^D:\\DeveloperToolbox\\residency-[0-9]{8}-[0-9]{4}\\isolated\\[a-z0-9-]+\\b7-files$/i.test(folder) ||
    path!==folder+'\\b7-edit.txt') throw Error('Unsafe file fixture');
  const source=performance.getEntriesByType('resource').find(entry=>entry.name.includes('/assets/bindings-'))?.name;
  if(!window.__gateCommands && (!source||new URL(source).origin!==location.origin))throw Error('Missing generated bindings');
  const commands=window.__gateCommands ?? Object.values(await import(source)).find(o=>typeof o?.listFileFavorites==='function');
  if(!commands)throw Error('Missing file manager bindings');
  const status=window.__b7file={writes:0,saved:0,reads:0,blocked:0,entry:null,version:null};
  // Isolate quick access in this renderer; never pin/unpin an OS favourite.
  // All scope checks, folder resolution, read, revision and save use production IPC.
  commands.listFileFavorites=async()=>({status:'ok',data:[folder]});
  const read=commands.readTextFile,save=commands.saveTextFile;
  commands.readTextFile=async request=>{
    const result=await read(request);
    if(result.status==='ok' && request.entryRef===status.entry){
      status.reads++;
      status.version=result.data.revision;
    }
    return result;
  };
  commands.saveTextFile=async request=>{
    if(!status.armed || request.entryRef!==status.entry || request.content!==modified ||
        request.expectedRevision!==status.version || status.writes!==0) {
      status.blocked++;
      throw Error('Unexpected or repeated text save');
    }
    status.armed=false;
    status.writes++;
    const result=await save(request);
    if(result.status==='ok')status.saved++;
    return result;
  };
}
function fileStatus(modified) {
  const {writes,saved,reads,blocked}=window.__b7file;
  const editor=document.querySelector('.file-text-editor');
  const value=[...editor?.querySelectorAll('.cm-content .cm-line')??[]].map(n=>n.textContent).join('\n');
  const raw=localStorage.getItem('toolbox:workspace-resume-v2')??'';
  return {writes,saved,reads,blocked,status:editor?.querySelector('[data-status]')?.dataset.status,
    edited:value===modified,attached:!!editor,storageSafe:!raw.includes(modified)&&!raw.includes('b7-edit.txt')};
}
async function startFile(args,file) {
  const {call,until,cdp,nav,r,state}=args;
  await call(installFile,file.folder,file.path,modified);
  await nav('/files/explorer');
  await until(()=>call(folder=>{
    const item=[...document.querySelectorAll('.fm-sidebar button.fm-favorite')].find(button=>button.title===folder);
    if(!item)return false;
    item.click();return true;
  },file.folder),9500,'isolated folder shortcut');
  await until(()=>call(path=>{
    const item=[...document.querySelectorAll('.file-entry-pane button[data-entry-ref]')].find(button=>
      button.title.replace(/^\\\\\?\\/,'').toLowerCase()===path.toLowerCase());
    if(!item || !item.dataset.entryRef)return false;
    window.__b7file.entry=item.dataset.entryRef;
    item.click();
    return true;
  },file.path),10000,'scoped file entry');
  await until(()=>call(original=>{
    const editor=document.querySelector('.file-text-editor .cm-content[contenteditable=true]');
    if(!editor||editor.textContent!==original||!window.__b7file.version)return false;
    editor.focus();
    return document.activeElement===editor;
  },original),8500,'actual CodeMirror text read');
  for(const type of ['keyDown','keyUp']) await cdp('Input.dispatchKeyEvent',{
    type,key:'a',code:'KeyA',windowsVirtualKeyCode:65,nativeVirtualKeyCode:65,modifiers:2,
  });
  await cdp('Input.insertText',{text:modified});
  await until(async()=>{const f=await call(fileStatus,modified);return f.edited&&f.status==='dirty';},6500,'file dirty indicator');
  const verify=async tag=>{
    const f=await call(fileStatus,modified);
    r.checks.push({tag:'b7-file-'+tag,...f,diskOriginal:file.disk()===original});
    check(f.attached&&f.edited&&f.status==='dirty'&&f.storageSafe&&!f.blocked&&!f.writes&&file.disk()===original,
      'Dirty text was lost, overwritten or persisted without consent');
  };
  await verify('edited');
  await state('b7-file-edited');
  return {verify,async finish(){
    await nav('/files/explorer');
    await verify('returned');
    await call(()=>{window.__b7file.armed=true;});
    await button(args,'.file-text-editor button[aria-label="保存"]');
    await until(async()=>{
      const f=await call(fileStatus,modified);
      return f.saved===1&&f.status==='saved'&&file.disk()===modified;
    },8000,'single explicit file save');
    const f=await call(fileStatus,modified);
    check(!f.blocked&&f.writes===1&&f.storageSafe,'File was saved more than once');
    r.checks.push({tag:'b7-file-saved',...f,diskMatches:true});
    // Release undo history only after its explicit save is durable.
    await call(()=>{
      const close=document.querySelector('[data-workspace-path="/files/explorer"]')?.closest('.workspace-tab')?.querySelector('.workspace-tab__close');
      if(!close)throw Error('Missing file workspace close');
      close.click();
    });
    await until(()=>call(()=>!document.querySelector('.file-text-editor')),7000,'file tab released');
    await state('b7-file-closed');
  }};
}


async function startTerminal(args,shell) {
  const {call,until,cdp,nav,r,state,holdMs}=args;
  check(['powerShell7','windowsPowerShell'].includes(shell),'The synthetic PTY command requires PowerShell');
  await nav('/terminal/local');
  await button(args,'.terminal-tabs__list .terminal-tab__select[title="Fixture"]');
  const status=()=>call(()=>window.__b2?.());
  await until(async()=>{const p=await status();return p.same&&p.starts===1&&p.started&&p.prompts>=1;},20000,'mixed PTY prompt');
  const ticks=Math.ceil(holdMs/1000)+12;
  // Only this bounded in-process PowerShell loop runs in the disposable PTY.
  // The product acknowledges complete 5,000-character blocks only. Emit a
  // fixed payload every second. Keep the shell command compact to isolate
  // command marker transport from the output stress test.
  const base='"B2READY=$PID#";for($b7='+ticks+';$b7;$b7--){Start-Sleep -Seconds 1;"x"*1500;"B2LATE=$PID#"};"B2RETURN=$PID#"';
  const command=r.label.includes('stress')?(base+'; #').padEnd(240,'z'):base;
  r.checks.push({tag:'b7-pty-command',ticks,length:command.length,encoded:Buffer.from(command).toString('base64').length});
  await call(command=>{
    const field=document.querySelector('.terminal-tab-view:not(.is-hidden) .terminal-pane.is-active .xterm-helper-textarea');
    if(!field||field.closest('.xterm').hidden)throw Error('No active PTY input');
    field.focus();
    if(document.activeElement!==field)throw Error('PTY did not receive focus');
    const clipboardData=new DataTransfer();
    clipboardData.setData('text/plain',command);
    field.dispatchEvent(new ClipboardEvent('paste',{clipboardData,bubbles:true,cancelable:true}));
  },command);
  for(const type of ['rawKeyDown','keyUp'])await cdp('Input.dispatchKeyEvent',{
    type,key:'Enter',code:'Enter',windowsVirtualKeyCode:13,nativeVirtualKeyCode:13,
  });
  await until(async()=> (await status()).phases.some(item=>item.name==='READY'),9000,'bounded PTY output');
  const verify=async tag=>{
    const value=await status();
    check(value&&value.starts===1&&value.requests===1&&!value.closes&&value.attached&&!value.gaps&&!value.unexpected&&
      !value.errors.length&&new Set(value.phases.map(item=>item.key)).size===1,'PTY generation changed or output interrupted');
    const pulses=value.phases.filter(item=>item.name==='LATE');
    const sample={tag:'b7-pty-'+tag,shell,units:value.units,acked:value.acked,gaps:value.gaps,
      prompts:value.prompts,starts:value.starts,pulses:pulses.length,hidden:pulses.filter(item=>item.hidden).length,
      same:value.same,attached:value.attached,concealed:value.hidden,finished:value.finished,
      returned:value.phases.filter(item=>item.name==='RETURN').length,views:value.count};
    r.checks.push(sample);
    return sample;
  };
  await verify('started');
  await state('b7-pty-started');
  return {verify,async finish(){
    const active=await call(()=>!!document.querySelector('main:not([hidden]) .terminal-workspace'));
    if(!active)await nav('/terminal/local');
    await verify('before-completion');
    await state('b7-pty-waiting');
    try {
      await until(async()=>{
        const value=await status();
        return value.same&&!value.hidden&&value.phases.some(item=>item.name==='RETURN')&&value.finished.includes(0);
      },30000,'one completed PowerShell loop');
    } catch(error) {
      await verify('timeout');
      r.checks.push({tag:'b7-pty-focus',...await call(()=>({
        selected:!!document.querySelector('.terminal-tab.is-active .terminal-tab__select[title="Fixture"]'),
        overview:!!document.querySelector('.terminal-tabs__overview[aria-selected=true]'),
        activePane:!!document.querySelector('.terminal-tab-view:not(.is-hidden) .terminal-pane.is-active'),
        activeTerminal:!!document.querySelector('main:not([hidden]) .terminal-workspace .xterm:not([hidden])'),
      }))});
      throw error;
    }
    const ending=await verify('completed');
    check(ending.pulses===ticks&&ending.hidden>0&&ending.units>=ending.acked&&ending.units-ending.acked<5000,'PTY output did not drain');
    await button(args,'.terminal-workspace .terminal-tab.is-active .terminal-tab__close');
    await until(async()=>{const value=await status();return value.closes===1&&!value.attached&&!value.count;},12000,'explicit PTY close');
    const value=await status();
    check(value.starts===1&&value.closes===1&&!value.gaps&&!value.unexpected&&!value.errors.length,'PTY cleanup failed');
    r.checks.push({tag:'b7-pty-closed',closes:value.closes,views:value.count,starts:value.starts});
    await state('b7-pty-closed');
  }};
}

function approvalPanel() {
  const panel=document.querySelector('.ai-chat-questions');
  const deny=panel?.querySelector('.ai-chat-questions__skip');
  return !!(panel?.innerText.includes('将列出的文件加入 Git 暂存区') &&
    deny?.textContent.trim()==='拒绝' && !deny.disabled && deny.getBoundingClientRect().width>0);
}
function calls(model,kind) {
  check(!model.errors.length,'Loopback model errors: '+model.errors.join(','));
  return model.calls.filter(item=>item.kind===kind);
}
async function startApproval(args,model,ids,long) {
  const {call,until,nav,state,r,delay}=args;
  await nav('/ai/chat');
  const row='.ai-chat-conversation-row__select[title="B1 Fixture"]';
  await until(()=>call(row=>{
    if(document.querySelector(row))return true;
    const project=[...document.querySelectorAll('.ai-chat-group-row__toggle')].find(el=>el.innerText.includes('B7 Approval'));
    if(project?.getAttribute('aria-expanded')==='false')project.click();
    return false;
  },row),12000,'isolated project chat');
  await button(args,row);
  await call(id=>{
    const commands=window.__b3.commands;
    const generate=commands.startAiChatGeneration;
    commands.startAiChatGeneration=(request,...rest)=>{
      if(request.conversationId!==id || request.commandPermission!=='askApproval' ||
          request.webSearchEnabled || request.mcpPluginIds?.length || request.content.trim()!=='B7-APPROVAL') {
        throw Error('Only the isolated, approval-required Agent prompt is allowed');
      }
      return generate(request,...rest);
    };
  },ids.conversation);
  await until(()=>call(()=>{
    const text=document.querySelector('.ai-chat-primary-pane textarea');
    if(!text||text.disabled||!text.getBoundingClientRect().width)return false;
    Object.getOwnPropertyDescriptor(HTMLTextAreaElement.prototype,'value').set.call(text,'B7-APPROVAL');
    text.dispatchEvent(new Event('input',{bubbles:true}));
    return true;
  }),9000,'isolated approval input');
  await delay(90);
  await button(args,'.ai-chat-primary-pane button.ai-chat-send[type="submit"]');
  await until(()=>calls(model,'b7-approval').length===1,25000,'single approval model request');
  const currentTask=()=>call(id=>window.__b1.activeTask(id),ids.conversation);
  const task=await until(currentTask,6500,'active Agent task');
  await call((id,task)=>{
    const commands=window.__b3.commands;
    const control=commands.controlAiAgentTask;
    const receipt=window.__b7Denial={sent:0,accepted:0,blocked:0};
    commands.controlAiAgentTask=async request=>{
      const answer=request.action?.answerQuestion;
      if(receipt.sent || request.conversationId!==id || request.taskId!==task ||
          !answer?.id || answer.index!==0 || answer.answer?.choice!==1) {
        receipt.blocked++;
        throw Error('The mixed fixture may deny its own isolated approval only once');
      }
      receipt.sent++;
      const result=await control(request);
      if(result.status==='ok')receipt.accepted++;
      return result;
    };
  },ids.conversation,task);
  if(!long)await until(()=>call(approvalPanel),12000,'pre-hide approval');
  check(!calls(model,'b7-denied').length && await model.approvalDirectoryClean(),'Unexpected pre-approval side effect');
  r.checks.push({tag:'b7-approval-issued',waiting:await call(approvalPanel),streaming:!calls(model,'b7-approval')[0].done});
  await state('b7-agent-started');
  async function verify(tag) {
    const request=calls(model,'b7-approval');
    const same=await currentTask()===task;
    const clean=await model.approvalDirectoryClean();
    const denied=calls(model,'b7-denied').length;
    const view=await call(()=>{
      const {starts,detaches,saves,reads,attached}=window.__b1.report();
      return {starts,detaches,saves,reads,attached,denial:window.__b7Denial};
    });
    r.checks.push({tag:'b7-approval-'+tag,same,clean,denied,count:request.length,toolIssued:!!request[0]?.done,streamFrames:request[0]?.paced??0,...view});
    check(same&&clean&&request.length===1&&!denied&&view.starts===1&&!view.denial.sent&&!view.denial.blocked,
      'Approval was lost, replayed or resolved while hidden');
  }
  return {verify,async reject(){
    await until(()=>call(approvalPanel),13000,'same approval after notification');
    await verify('returned');
    const selector='.ai-chat-questions .ai-chat-agent-tool__trigger';
    if(!await call(()=>!!document.querySelector('.ai-chat-questions .ai-chat-agent-tool__payload pre')))await button(args,selector);
    await until(()=>call(()=>document.querySelector('.ai-chat-questions .ai-chat-agent-tool__payload pre')?.innerText.includes('B7-DO-NOT-STAGE.txt')),4000,'specific fixture approval details');
    // The only allowed response is an explicit denial of this synthetic
    // request, in the empty, non-repository D-drive directory.
    await call(()=>{
      const panels=document.querySelectorAll('.ai-chat-questions');
      const panel=panels[0],deny=panel?.querySelector('.ai-chat-questions__skip');
      if(panels.length!==1||!panel.innerText.includes('将列出的文件加入 Git 暂存区')||
        !panel.innerText.includes('B7-DO-NOT-STAGE.txt')||deny?.textContent.trim()!=='拒绝'||deny.disabled){
        throw Error('Missing unambiguous denial target');
      }
      deny.click();
    });
    await until(()=>calls(model,'b7-denied').length===1&&calls(model,'b7-denied')[0].done,17000,'one acknowledged Git denial');
    await until(async()=>!await currentTask(),14000,'Agent terminal state');
    const outcome=await call(async id=>{
      const {commands,data}=window.__b3;
      const {items}=await data(commands.listAiChatMessages({conversationId:id,beforeSequence:null,limit:20}));
      return {sent:items.filter(item=>item.role==='user'&&item.content==='B7-APPROVAL').length,
        resolved:items.filter(item=>item.role==='assistant'&&item.status==='completed'&&item.content==='B7-DENIED-RESULT').length};
    },ids.conversation);
    const clean=await model.approvalDirectoryClean();
    const denial=await call(()=>window.__b7Denial);
    r.checks.push({tag:'b7-approval-rejected',...outcome,clean,denial});
    check(denial.sent===1&&denial.accepted===1&&!denial.blocked,'No exact acknowledgement for the isolated denial');
    check(outcome.sent===1&&outcome.resolved===1&&clean,'Approval response did not settle safely');
    await state('b7-agent-finished');
  }};
}


async function startModelTest(args,model) {
  const {call,nav,until,state,r}=args;
  await nav('/settings/appearance');
  await nav('/settings/ai/models');
  await call(async(model,url)=>{
    const {commands,data}=window.__b3;
    const providers=await data(commands.listAiProviders());
    const models=await data(commands.listAiModels());
    if(providers.length!==1||providers[0].baseUrl!==url||models.length!==1||models[0].modelId!==model||
        models[0].providerId!==providers[0].id)throw Error('Only the isolated loopback provider is allowed');
    const start=commands.startSettingsOperation;
    const read=commands.readSettingsOperation;
    const stats=window.__b7Receipt={starts:0,reads:0,wrong:0};
    let identity=null;
    commands.startSettingsOperation=(key,request)=>{
      if(request.kind!=='modelBatch'||request.request.length!==1||request.request[0].id!==models[0].id||identity){
        stats.wrong++;
        throw Error('Unexpected settings submission');
      }
      stats.starts++;
      identity=key;
      return start(key,request);
    };
    commands.readSettingsOperation=(key,after)=>{
      if(!identity||key.id!==identity.id||key.token!==identity.token)stats.wrong++;
      stats.reads++;
      return read(key,after);
    };
  },model.model,model.baseUrl);
  await until(()=>call(()=>{
    const entry=[...document.querySelectorAll('.ai-settings--model-pool button')].find(item=>
      item.textContent.includes('测试所选模型') && item.textContent.includes('(1)') && !item.disabled);
    if(!entry)return false;
    entry.click();return true;
  }),7500,'one model selected for mixed task');
  await until(()=>calls(model,'b7-model-test').length===1,4300,'model test accepted');
  const before=await call(operationInspect);
  r.checks.push({tag:'b7-model-running',...before,finished:calls(model,'b7-model-test')[0].done});
  check(!calls(model,'b7-model-test')[0].done,'Model test ended before hiding window');
  return {async verify(){
    await until(()=>calls(model,'b7-model-test')[0]?.done,5000,'model test completed detached');
    const hidden=await call(operationInspect);
    r.checks.push({tag:'b7-model-detached',...hidden});
    check(hidden.safe&&!hidden.progress&&calls(model,'b7-model-test').length===1,'Detached model progress still consumed or replayed');
  },async finish(){
    await nav('/settings/appearance');
    await nav('/settings/ai/models');
    await until(async()=> (await call(operationInspect)).success,10500,'model result after activation');
    const stats=await call(()=>window.__b7Receipt);
    r.checks.push({tag:'b7-receipt',...stats});
    check(stats.starts===1&&stats.reads>=1&&!stats.wrong&&calls(model,'b7-model-test').length===1,
      'Model operation replayed or receipt identity changed on settings open');
    await state('b7-model-test-finished');
    await button(args,'button[aria-label="关闭测试结果"]');
    await button(args,'.settings-navigation__back');
    await until(()=>call(()=>!!document.querySelector('#workspace-content')&&!document.querySelector('.settings-content')),8000,'return from settings');
  }};
}

async function hold(args,model,ids,workload) {
  const {call,hide,until,state,r,send,delay,verifyMenu,restore,holdMs}=args;
  const {agent,api,database,file,terminal,settings}=workload;
  const origin=await call(()=>performance.timeOrigin);
  await hide();
  const since=Date.now();
  const guarded=await call(()=>window.__toolboxResidency?.());
  r.checks.push({tag:'b7-protected',resources:guarded});
  check(guarded&&guarded.activeViews===0&&guarded.dirty>=2&&guarded.retainedViews>=3,
    'The transaction, file draft and terminal were not all protected');
  const first=await terminal.verify('hidden');
  await file.verify('hidden');
  await database.verify();
  await agent.verify('hidden');
  await api.verify();
  await settings.verify();
  await verifyMenu(2);
  await state('b7-mixed-menu');
  await delay(Math.max(0,holdMs-(Date.now()-since)));
  await state('b7-mixed-held');
  await database.verify();
  await file.verify('held');
  await agent.verify('held');
  const after=await terminal.verify('held');
  check(after.pulses>first.pulses&&after.hidden>first.hidden&&after.acked>first.acked,'No acknowledged background PTY output');
  const approval=calls(model,'b7-approval')[0];
  check(approval.done&&(holdMs<120000||approval.paced>0),'Approval did not arrive before notification');
  check(await call(()=>performance.timeOrigin)===origin,'A protected renderer was replaced');
  check(/^[a-f0-9-]{36}$/i.test(ids.conversation),'Expected synthetic conversation UUID');
  send('notification:'+ids.conversation);
  await until(()=>r.status.some(item=>item.line==='MEASURE notification true'),5500,'notification delivered to host');
  await until(()=>call(approvalPanel),13000,'notification opened approval in the original conversation');
  await state('b7-notification');
  await restore(true);
  check(await call(()=>performance.timeOrigin)===origin,'Repeated restore created another renderer');
  await agent.reject();
  await settings.finish();
  await api.finish();
  await database.finish();
  await file.finish();
  await terminal.finish();
}

export async function mixedScenario(args) {
  const {call,r,holdMs,state}=args;
  const disk=prepare(args);
  check(holdMs===6500||holdMs===126000,'Unexpected mixed verification interval');
  const long=holdMs>=120000;
  const model=await openModel();
  let api;
  try {
    // Short case starts already awaiting approval. Long case streams first
    // and asks during sleep, respecting the real 60-second approval deadline.
    const ids=await model.prepareApproval(call,long?104000:0);
    check(ids?.conversation&&ids.groupId,'No isolated project conversation');
    const {shell}=await call(installTerminal,null);
    api=await startMixedApi(args);
    const database=await startMixedDatabase(args);
    const file=await startFile(args,disk);
    const terminal=await startTerminal(args,shell);
    const agent=await startApproval(args,model,ids,long);
    const settings=await startModelTest(args,model);
    await hold(args,model,ids,{agent,api,database,file,terminal,settings});
    await state('b7-mixed-owners-released');
    const resources=await call(()=>window.__toolboxResidency?.());
    r.checks.push({tag:'b7-idle-before-schedule',resources});
    check(!resources?.dirty&&disk.disk()===modified&&await model.approvalDirectoryClean(),'A verified draft remained unsaved');
    // The schedule editor is a modal with its own consent path. Exercise an
    // independent draft after the mixed owners have all been settled.
    await mixedSchedule(args);
    check(calls(model,'b7-approval').length===1&&calls(model,'b7-denied').length===1&&
      calls(model,'b7-model-test').length===1&&disk.disk()===modified&&await model.approvalDirectoryClean(),
      'A settled mixed operation was replayed');
    await state('b7-mixed-verified');
  } finally {
    r.b7Model={requests:model.calls.map(({kind,done,paced})=>({kind,done,paced})),errors:[...model.errors]};
    try { await api?.close(); } finally { await model.close(); }
  }
}
