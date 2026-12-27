// For the isolated Windows run.mjs test runner only. No product source changes.
export async function installProbe(requested) {
  if(location.origin!=='http://127.0.0.1:1439' || window.__b2 || document.querySelector('.terminal-pane')) throw Error('Requires fresh fixture');
  const file=performance.getEntriesByType('resource').find(x=>x.name.includes('/assets/bindings-'));
  const module=file && await import(file.name);
  const commands=module && Object.values(module).find(v=>v && typeof v==='object' && typeof v.getNetworkDetails==='function');
  if(!commands)throw Error('No typed IPC');
  const data=async cmd=>{
    const res=await cmd;
    if(res.status!=='ok')throw Error(res.error.code);
    return res.data;
  };
  const profiles=await data(commands.listTerminalProfiles());
  const allowed=['powerShell7','windowsPowerShell','cmd','wslDefault'];
  const allowedShell=kind=>allowed.includes(kind) && profiles.some(p=>p.kind===kind && p.available);
  const shell=requested || allowed.find(allowedShell);
  if(!allowedShell(shell))throw Error('Requested test profile unavailable');
  const old=await data(commands.restoreTerminalWorkspace());
  if(old?.tabs?.length)throw Error('Refusing to overwrite a populated workspace');
  const id='fixture-tab',pane='fixture-pane';
  await data(commands.saveTerminalWorkspace({snapshot:{
    schemaVersion:1,activeTabId:id,fileTreeWidth:420,
    tabs:[{id,title:'Fixture',customTitle:true,color:'none',activePaneId:pane,splitRatio:50,
      panes:[{id:pane,shellKind:shell,lastKnownCwd:null,localAssetId:null,terminalAssetId:null}]}],
  }}));
  const start=commands.startTerminalSession;
  const close=commands.closeTerminalSession;
  const resize=commands.resizeTerminalSession;
  const ack=commands.acknowledgeTerminalOutput;
  const t={shell,requests:0,starts:0,closes:0,started:false,sequence:0,gaps:0,unexpected:0,prompts:0,finished:[],exits:0,errors:[],units:0,acked:0,resizes:0,firstPromptMs:null,phases:[]};
  let node=null,session=null,carry='',began=0;
  const paneSelector='.terminal-tab-view:not(.is-hidden) .terminal-pane.is-active';
  const state=()=>{
    const current=document.querySelector(paneSelector+' .xterm');
    return {...t,same:!!node && current===node,attached:!!node?.isConnected,hidden:node?.hidden??null,
      canvases:node?.querySelectorAll('canvas').length,visible:document.visibilityState,
      count:document.querySelectorAll('.terminal-workspace .xterm').length};
  };
  commands.startTerminalSession=async(request,channel)=>{
    if(request.paneId!==pane || request.shellKind!==shell || request.terminalAssetId || request.databaseConnectionId)throw Error('Unexpected terminal profile');
    t.requests++;
    node??=document.querySelector(paneSelector+' .xterm');
    began=performance.now();
    const receive=channel.onmessage;
    channel.onmessage=event=>{
      if(event.sequence!==t.sequence+1)t.gaps++;
      t.sequence=event.sequence;
      session??=event.sessionId;
      if(session!==event.sessionId)t.unexpected++;
      switch(event.type){
        case 'started': t.started=true;break;
        case 'failed':t.errors.push(event.error.code);break;
        case 'exited':t.exits++;break;
        case 'shellState':
          if(event.phase==='prompt'){
            t.prompts++;
            t.firstPromptMs??=performance.now()-began;
          }
          if(event.phase==='finished')t.finished.push(event.exitCode);
          break;
        case 'output':{
          t.units+=event.data.length;
          const combined=carry+event.data;
          // Only fixed synthetic result markers are reported, never user text.
          for(const match of combined.matchAll(/B2(READY|TAB|LATE|RETURN)=(\d+)#/g)){
            if(match.index+match[0].length>carry.length)
              t.phases.push({name:match[1],key:match[2],elapsedMs:performance.now()-began,hidden:node?.hidden??null,visibility:document.visibilityState});
          }
          carry=combined.slice(-48);
          break;
        }
      }
      receive(event);
    };
    const response=await start(request,channel);
    if(response.status==='ok'){
      t.starts++;
      session??=response.data.sessionId;
      if(session!==response.data.sessionId)t.unexpected++;
    }else t.errors.push(response.error.code);
    return response;
  };
  commands.resizeTerminalSession=async request=>{
    t.resizes++;
    return resize(request);
  };
  commands.acknowledgeTerminalOutput=async request=>{
    const response=await ack(request);
    if(response.status==='ok')t.acked+=request.charCount;
    else t.errors.push(response.error.code);
    return response;
  };
  commands.closeTerminalSession=async request=>{
    if(request.sessionId!==session)t.unexpected++;
    const response=await close(request);
    if(response.status==='ok')t.closes++;
    else t.errors.push(response.error.code);
    return response;
  };
  window.__b2=state;
  return {shell};
}

export async function terminalScenario({permit,mode,fresh,call,cdp,until,delay,nav,hide,restore,state,mark,r,startRoute,holdMs=5200}) {
  if(permit!=='--private-desktop'||mode!=='terminal'||!fresh||r.profile!=='fresh')throw Error('Fresh isolated terminal run only');
  const baseline=r.label?.startsWith('before-') || process.argv[3]==='before';
  const {shell}=await call(installProbe,startRoute??null);
  const inspect=()=>call(()=>window.__b2?.());
  const check=async tag=>{
    const report=await inspect();
    if(!report)throw Error('Consumer destroyed at '+tag);
    r.checks.push({tag:'b2-'+tag,...report});
    return report;
  };
  const waitFor=async(predicate,label,ms=10000)=>until(async()=>{
    const result=await inspect();
    if(!result)throw Error('Lost consumer at '+label);
    if(result.errors.length)throw Error(result.errors.join(','));
    return predicate(result);
  },ms,label);
  const phrase=(name,seconds=0)=>{
    if(shell==='cmd')return (seconds?'timeout /T '+seconds+' /NOBREAK >NUL & ':'')+'echo B2'+name+'=%B2_MARK%#';
    if(shell==='wslDefault')return (seconds?'sleep '+seconds+'; ':'')+"printf 'B2"+name+"=%s#\\n' $$";
    return (seconds?'Start-Sleep -Seconds '+seconds+'; ':'')+"[Console]::WriteLine(('B2"+name+"=' + $PID + '#'))";
  };
  const key=async line=>{
    await call(line=>{
      const field=document.querySelector('.terminal-tab-view:not(.is-hidden) .terminal-pane.is-active .xterm-helper-textarea');
      if(!field||field.closest('.xterm').hidden)throw Error('Missing active terminal input');
      field.focus();
      if(document.activeElement!==field)throw Error('Terminal input has no focus');
      const data=new DataTransfer();
      data.setData('text/plain',line);
      field.dispatchEvent(new ClipboardEvent('paste',{bubbles:true,cancelable:true,clipboardData:data}));
    },line);
    const enter={key:'Enter',code:'Enter',windowsVirtualKeyCode:13,nativeVirtualKeyCode:13};
    await cdp('Input.dispatchKeyEvent',{...enter,type:'rawKeyDown'});
    await cdp('Input.dispatchKeyEvent',{...enter,type:'keyUp'});
  };
  const has=name=>s=>s.phases.some(e=>e.name===name);
  const select=async()=>{
    await until(()=>call(()=>!!document.querySelector('.terminal-tabs__list .terminal-tab__select[title="Fixture"]')),6000,'test tab');
    await call(()=>document.querySelector('.terminal-tabs__list .terminal-tab__select[title="Fixture"]').click());
  };
  await nav('/terminal/local');
  await mark('terminal-create');
  await select();
  await waitFor(s=>s.same&&s.starts===1&&s.started&&s.prompts>=1,'first real shell prompt',20000);
  await delay(180);
  await check('first');
  if(shell==='cmd'){
    await key('set B2_MARK=%RANDOM%');
    await waitFor(s=>s.prompts>=2,'cmd prompt after private marker');
  }
  await key(phrase('READY'));
  await waitFor(has('READY'),'first terminal command');
  await delay(180);
  await check('ready');
  await key(phrase('TAB',2));
  await delay(120);
  await call(()=>document.querySelector('.terminal-tabs__overview').click());
  await waitFor(s=>(baseline || s.hidden) && has('TAB')(s),'output under asset list');
  await check('tab');await mark('terminal-tab');
  await select();
  await waitFor(s=>s.same&&!s.hidden,'same tab after overview');
  await delay(240);
  await key(phrase('LATE',4));
  await delay(120);
  await nav('/overview');
  await check('switched');
  await hide();
  await mark('terminal-hidden');
  await delay(holdMs);
  await check('tray');await mark('terminal-tray');
  await restore();
  await nav('/terminal/local');
  await waitFor(s=>s.same&&!s.hidden&&has('LATE')(s),'same terminal after restore');
  await check('back');
  await key(phrase('RETURN'));
  await waitFor(has('RETURN'),'post-resume command');
  await delay(400);
  const final=await check('verified');
  const closeOk=await call(()=>{
    const button=document.querySelector('.terminal-tab.is-active .terminal-tab__close');
    if(!button)return false;
    button.click();
    return true;
  });
  if(!closeOk)throw Error('No active test tab to close');
  await waitFor(s=>s.closes===1&&!s.attached,'explicit terminal close');
  await delay(650);
  const closed=await check('closed');
  await state('terminalClosed');await mark('terminal-closed');
  const order=final.phases.map(x=>x.name).join(',');
  if(order!=='READY,TAB,LATE,RETURN'||new Set(final.phases.map(p=>p.key)).size!==1||
     (!baseline&&(!final.phases.find(p=>p.name==='TAB')?.hidden||!final.phases.find(p=>p.name==='LATE')?.hidden))||
     !final.same||closed.requests!==1||closed.starts!==1||closed.closes!==1||closed.gaps||closed.unexpected||
     closed.count||closed.errors.length||final.units<final.acked||final.units-final.acked>=5000)throw Error('Terminal continuity checks failed');
  if(['powerShell7','windowsPowerShell'].includes(shell)&&final.finished.filter(code=>code===0).length<4)
    throw Error('PowerShell completion markers missing');
}
