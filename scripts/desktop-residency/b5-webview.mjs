import {dirname,join} from 'node:path';
import {fileURLToPath} from 'node:url';
import {existsSync,mkdirSync,readFileSync,realpathSync,writeFileSync} from 'node:fs';
const base=dirname(fileURLToPath(import.meta.url)), route='/files/explorer', cloud='/files/drafts';
const marker='B5-first', update='B5-revised-at-the-source', dirty='B5-unsaved-draft';
function check(result,msg){if(!result)throw new Error(msg);}
function corpus(args) {
  const {r,permit,fresh}=args, profile=join(base,'isolated',r.label), folder=join(profile,'b5-files');
  check(permit==='--private-desktop' && r.loopback && fresh && /^(?:[a-z0-9]+)-documents-[a-z0-9-]+$/i.test(r.label)
    && /^D:\\DeveloperToolbox\\[a-z0-9-]+$/i.test(base) && process.platform==='win32'
    && realpathSync.native(profile).toLowerCase()===profile.toLowerCase() && !existsSync(folder),'Isolated documents only');
  mkdirSync(folder);
  const content={'preview.html':'<p>'+marker+'</p>','notes.md':'# '+marker,'body.txt':marker,'items.csv':'test,value\nA,1'};
  for(const [name,body] of Object.entries(content))writeFileSync(join(folder,name),body,{flag:'wx'});
  function file(name){
    const path=join(folder,name);
    check(Object.hasOwn(content,name) && realpathSync.native(path).toLowerCase()===path.toLowerCase(),'Unknown fixture');
    return path;
  }
  function replace(name){
    check(readFileSync(file(name),'utf8')===content[name],'Test file changed before external edit');
    content[name]=content[name].replace(marker,update);writeFileSync(file(name),content[name]);
  }
  return {folder,replace,content,unchanged:name=>readFileSync(file(name),'utf8')===content[name]};
}
function install(folder) {
  if(!['http://127.0.0.1:1439','http://tauri.localhost'].includes(location.origin) || !window.__gateCommands ||
     !/^D:\\DeveloperToolbox\\[a-z0-9-]+\\isolated\\[a-z0-9-]+\\b5-files$/i.test(folder))throw Error('Refuse external work');
  if(window.__b5)return;
  const c=window.__gateCommands;
  c.listFileFavorites=async()=>({status:'ok',data:[folder]});
  const save=c.saveTextFile;
  const state=window.__b5={attempts:0,written:0,failures:[],ref:null,invalidated:false};
  const resolve=c.resolveViewEntries;
  c.resolveViewEntries=async entries=>{
    const result=await resolve(entries);
    if(result.status==='error'&&result.error.code==='file.view_changed')state.invalidated=true;
    return result;
  };
  c.saveTextFile=async req=>{
    if(req.entryRef!==state.ref||req.content!=='B5-unsaved-draft'||state.attempts>=2)throw Error('Unexpected write');
    state.attempts++;
    if(state.attempts===1){
      state.failures.push('simulated');
      return {status:'error',error:{code:'file.write_failed',message:'模拟保存失败',requestId:crypto.randomUUID()}};
    }
    const value=await save(req);
    if(value.status==='ok')state.written++;
    else state.failures.push(value.error.code);
    return value;
  };
}
function editorState(){
  const host=document.querySelector('.file-text-editor'),tab=host?.querySelector('.file-text-editor__identity strong')??host?.querySelector('strong');
  const body=host?.querySelector('.cm-content');
  return {file:tab?.textContent,status:host?.querySelector('[data-status]')?.dataset.status,
   editable:!!body?.getBoundingClientRect().width,source:body?.textContent??'',
   html:!!host?.querySelector('iframe[sandbox=""]'),markdown:!!host?.querySelector('.editor-markdown-preview'),
   preview:!!host?.querySelector('button[aria-label="编辑源代码"]'),
   undo:!!host?.querySelector('button[aria-label="撤销"]:not([disabled])'),
   redo:!!host?.querySelector('button[aria-label="重做"]:not([disabled])')};
}
function click(query) {
 const el=[...document.querySelectorAll(query)].find(n=>!n.disabled&&n.getBoundingClientRect().width>0);
 if(!el)return false;
 el.click();return true;
}
async function insert({call,cdp,until},query,content) {
 await until(()=>call(query=>{const editor=document.querySelector(query);if(!editor?.getBoundingClientRect().width)return false;
    editor.focus();return document.activeElement===editor},query),7500,'focus actual text editor');
 for(const type of ['keyDown','keyUp'])await cdp('Input.dispatchKeyEvent',{type,key:'a',code:'KeyA',windowsVirtualKeyCode:65,nativeVirtualKeyCode:65,modifiers:2});
 await cdp('Input.insertText',{text:content});
}
async function prepareCloud(){
 const c=window.__gateCommands;
 const unwrap=result=>{if(result.status!=='ok')throw Error(result.error.code);return result.data};
 const existing=unwrap(await c.getCloudLibrary());
 if(!existing.id)throw Error('Empty library scope');
 const first=unwrap(await c.createCloudDocument({kind:'text',parentId:null,name:'B5-Local-Text'}));
 const saved=unwrap(await c.saveCloudDocument({id:first.meta.id,expectedRevision:first.meta.revision,content:'B5-first'}));
 return {id:first.meta.id,revision:saved.meta.revision};
}
function cloudState(){
 const body=document.querySelector('.cloud-documents .cm-content,.cloud-documents__editor .cm-content,[class*="cloud-documents"] .cm-content');
 return {text:body?.textContent??'',visible:!!body?.getBoundingClientRect().width};
}

export async function documentsScenario(args){
 const {call,cdp,nav,hide,restore,state,r,until,delay,holdMs,mark}=args;
 const fixture=corpus(args);
 const open=async(name)=>{
   await until(()=>call((folder,name)=>{
     const path=folder+'\\'+name;
     const target=[...document.querySelectorAll('.file-entry-pane button[data-entry-ref]')].find(x=>x.title.replace(/^\\\\\?\\/,'').toLowerCase()===path.toLowerCase());
     if(!target?.dataset.entryRef)return false;
     window.__b5.ref=target.dataset.entryRef;
     target.click();return true;
   },fixture.folder,name),9500,'select '+name);
   await until(async()=>{const x=await call(editorState);return x.file===name&&x.status==='saved'},9000,'initial read '+name);
 };
 const action=label=>until(()=>call(click,'.file-text-editor button[aria-label="'+label+'"]'),6000,'editor command '+label);
 const requireText=(s,stage)=>until(async()=>{const x=await call(editorState);return x.editable&&x.source===s},9000,stage);

 await call(install,fixture.folder);
 const remote=await call(prepareCloud);
 await nav(route);
 await until(()=>call(folder=>{
   const f=[...document.querySelectorAll('.fm-sidebar button.fm-favorite')].find(x=>x.title===folder);if(!f)return false;
   f.click();return true;
 },fixture.folder),8000,'isolated document folder');
 for(const [name,kind] of [['preview.html','html'],['items.csv','csv'],['notes.md','markdown']]){
   await open(name);
   await until(async()=>{const x=await call(editorState);return x.preview&&(kind==='csv'||x[kind])},10000,'preview '+kind);
   await action('编辑源代码');
   await requireText(fixture.content[name].replaceAll('\n',''),'source of '+name);
   await action('预览');
   await until(async()=>{const x=await call(editorState);return x.preview&&(kind==='csv'||x[kind])},10000,'preview again '+kind);
   check(fixture.unchanged(name),'Switching modes unexpectedly wrote to disk');
   r.checks.push({tag:'b5-'+kind,source:true,preview:true,diskUnchanged:true});
 }
 await action('编辑源代码');await requireText(fixture.content['notes.md'],'reopen Markdown');
 await state('documents-clean');
 await nav(cloud);
 await until(()=>call(click,'#cloud-tree-'+remote.id+' .cloud-documents__row'),8500,'cloud fixture tree selection');
 const cloudRead=async expected=>until(async()=>{const x=await call(cloudState);return x.visible&&x.text===expected},12000,'active cloud text');
 await cloudRead(marker);
 await until(()=>call('!document.querySelector(".file-text-editor")'),3500,'inactive clean local editor detached');
 await state('documents-cloud-open');
 await nav('/overview');
 await until(async()=>!(await call(cloudState)).text,3500,'inactive clean cloud editor detached');
 await state('documents-rest');
 const revised=await call(async ({id,revision},content)=>{
   const save=await window.__gateCommands.saveCloudDocument({id,content,expectedRevision:revision});
   if(save.status!=='ok'||save.data.meta.revision===revision)throw Error('second isolated writer could not publish');
   return save.data.meta.revision;
 },remote,update);
 await state('documents-revised');
 await hide();await mark('documents-clean-sleep');await delay(holdMs);
 await restore(true);
 await call(install,fixture.folder);
 await nav(cloud);
 await cloudRead(update);
 await state('documents-cloud-refreshed');
 await nav(route);
 await until(async()=>{const x=await call(editorState);return x.file==='notes.md'&&x.status==='saved'},9500,'restore unchanged file');
 await requireText(fixture.content['notes.md'],'preserve original source view');
 await nav('/overview');await until(()=>call('!document.querySelector(".file-text-editor")'),3500,'release unchanged file');
 fixture.replace('notes.md');
 await nav(route);
 // A different stamp cannot carry the old selection or caret, even for the
 // same path. Reselect the verified entry to get the new revision.
 await until(()=>call('!!window.__b5?.invalidated'),5500,'changed revision invalidated by Rust');
 await until(()=>call('!!document.querySelector(".file-entry-pane button[data-entry-ref]") && !document.querySelector(".file-text-editor")'),4500,'reselect file required');
 await open('notes.md');
 if((await call(editorState)).preview)await action('编辑源代码');
 await requireText(fixture.content['notes.md'],'reload externally revised Markdown');
 check(fixture.unchanged('notes.md'),'Reattach rewrote external changes');
 await state('documents-local-refreshed');
 await open('body.txt');await requireText(marker,'load scoped text');
 await insert(args,'.file-text-editor .cm-content',dirty);
 await requireText(dirty,'dirty text');
 await action('撤销');await requireText(marker,'undo original text');
 await action('重做');await requireText(dirty,'redo dirty text');
 await action('保存');
 await until(async()=>{const x=await call(editorState);return x.status==='error'&&x.source===dirty},6000,'retain draft after failed save');
 check(fixture.unchanged('body.txt'),'Failed save changed disk');
 await nav('/overview');await hide();await delay(2400);await restore(true);
 await nav(route);await requireText(dirty,'restore rejected draft');
 fixture.replace('body.txt');
 await action('保存');
 await until(()=>call(()=>window.__b5.failures[1]==='file.save_conflict'),6500,'real revision conflict');
 await requireText(dirty,'retain conflict buffer');
 const protectedDraft=await call(()=>({attempts:window.__b5.attempts,writes:window.__b5.written,failures:window.__b5.failures}));
 check(!protectedDraft.writes&&protectedDraft.attempts===2&&fixture.unchanged('body.txt'),'Conflict caused a write or lost revision');
 r.checks.push({tag:'b5-file-protection',...protectedDraft,kept:true});
 await state('documents-conflict');
 const closeLocal=()=>call(()=>document.querySelector('[data-workspace-path="/files/explorer"]')?.closest('.workspace-tab')?.querySelector('.workspace-tab__close')?.click());
 const confirm=async label=>until(()=>call(label=>{
   const item=[...document.querySelectorAll('[role=dialog] button,[role=alertdialog] button')].find(b=>!b.disabled&&b.textContent.trim()===label);
   if(!item)return false;item.click();return true;
 },label),6000,'confirm '+label);
 await closeLocal();await confirm('取消');await requireText(dirty,'discard refusal retains buffer');
 await delay(250);await closeLocal();await confirm('放弃并继续');
 await until(()=>call('!document.querySelector(".file-text-editor")'),5000,'closed local editor released');
 check(fixture.unchanged('body.txt'),'Explicit discard changed disk');
 await nav(cloud);await cloudRead(update);
 const saved=await call(async(id,revision)=>{
   const c=window.__gateCommands;
   const read=await c.readCloudDocument(id);
   if(read.status!=='ok'||read.data.meta.revision!==revision)return false;
   const orig=c.saveCloudDocument;
   window.__b5.cloudWrites=0;
   c.saveCloudDocument=async request=>{
     if(request.id!==id||request.expectedRevision!==revision||++window.__b5.cloudWrites!==1)throw Error('Unexpected cloud save');
     return orig(request);
   };
   return true;
 },remote.id,revised);
 check(saved,'Restoration must not write cloud data');
 await insert(args,'[class*="cloud-documents"] .cm-content',dirty);
 await cloudRead(dirty);
 await nav('/overview');
 await until(()=>call(async (id,dirty)=>{
   const x=await window.__gateCommands.readCloudDocument(id);
   return x.status==='ok'&&x.data.content===dirty&&window.__b5.cloudWrites===1;
 },remote.id,dirty),9000,'one cloud autosave from original edit');
 await nav(cloud);await cloudRead(dirty);await state('documents-cloud-verified');
 r.checks.push({tag:'b5-completed',handoff:holdMs>120000,cloudWrites:1,localWrites:0,explicitDiscard:true,remoteRevisionChanged:true});
}
