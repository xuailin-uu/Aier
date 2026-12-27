// Imported only by the lab's isolated runner. Real Tauri/React, Rust, SQLite,
// Agent runtime, channels and Team scheduler. Only the model is synthetic.
import {createServer} from 'node:http';
import {once} from 'node:events';
import {readdir,readFile,realpath} from 'node:fs/promises';
import {join} from 'node:path';
import {fileURLToPath} from 'node:url';

function latch(){
  let release;
  const pending=new Promise(done=>{release=done});
  return {pending,release};
}
export async function openFixture(activeIntervalMs = 0) {
  const chat=latch(),team=latch(),calls=[],errors=[];
  let approvalRoot,approvalGroup,approvalDelayMs=0;
  const model='fixture-b1',usage={prompt_tokens:101,completion_tokens:9,total_tokens:110};
  const server=createServer(async(req,res)=>{
    try{
      if(req.socket.remoteAddress!=='127.0.0.1')throw Error('unexpected-endpoint');
      // PortProcessesService visits local listeners during the startup snapshot.
      if(req.method==='GET'&&req.url==='/'&&req.headers['user-agent']==='Aier/port-probe'){
        calls.push({kind:'local-port-probe',at:Date.now(),done:true});
        res.writeHead(204,{Connection:'close'});
        res.end();
        return;
      }
      if(req.method!=='POST'||req.url!=='/v1/chat/completions'){
        const method=['GET','HEAD','POST','OPTIONS'].includes(req.method)?req.method:'other';
        const path=['/','/favicon.ico','/v1','/v1/','/v1/models','/v1/chat/completions','/models','/models/tags','/api/tags',
          '/v1/responses','/v1/embeddings','/health','/healthz','/json/version','/json/list'].includes(req.url)?req.url:'other';
        calls.push({kind:'unexpected',at:Date.now(),method,path});
        throw Error('unexpected-endpoint');
      }
      const chunks=[];let size=0;
      for await (const chunk of req){
        size+=chunk.length;
        if(size>8*1024*1024)throw Error('oversized-fixture');
        chunks.push(chunk);
      }
      const body=JSON.parse(Buffer.concat(chunks).toString('utf8'));
      if(body.model!==model||!Array.isArray(body.messages))throw Error('unexpected-model');
      const messages=body.messages,last=messages.at(-1),raw=last?.content;
      const text=typeof raw==='string'?raw:Array.isArray(raw)?raw.map(part=>part.text??'').join(''):'';
      const system=String(messages[0]?.content??'');
      const clock=body.tools?.some(tool=>tool.function?.name==='current_datetime');
      let kind='auxiliary',reply='B1 Fixture',gate,tool;
      if(!body.tools?.length&&system.includes('READ')&&system.includes('SKIP')){
        kind='recall';reply='SKIP';
      }else if(text.includes('你负责识别当前用户的意图和分工')){
        kind='plan';reply=JSON.stringify({mode:'discuss',reason:'各自发表意见'});
      }else if(text.includes('你是团队中 myMemberId 对应的成员')){
        const matches=[...text.matchAll(/"jobId"\s*:\s*"([0-9a-f-]{36})"/gi)];
        if(!matches.length)throw Error('job-protocol');
        const id=matches.at(-1)[1];
        kind='member';gate=team;
        reply=JSON.stringify({jobId:id,summary:'B1-MEMBER-RESULT',completed:true,blocker:'',evidence:[]});
      }else if(text.includes('你是本群主控。')){
        kind='synthesis';reply=JSON.stringify({summary:'B1-TEAM-RESULT'});
      }else if(approvalRoot&&messages.length===1&&last.role==='user'&&text==='请仅回复：OK'&&body.stream===true&&body.max_tokens===16){
        kind='b7-model-test';reply='OK';
      }else if(approvalRoot&&last?.role==='tool'&&last.tool_call_id==='b7-deny'){
        if(!text.includes('ai.project_git_declined')&&!text.includes('本次 Git 操作未获确认'))throw Error('approval-not-denied');
        kind='b7-denied';reply='B7-DENIED-RESULT';
      }else if(approvalRoot&&text.trim()==='B7-APPROVAL'){
        if(calls.some(c=>c.kind==='b7-approval'))throw Error('duplicate-approval');
        const legacy=body.tools?.some(t=>t.function?.name==='project_git');
        if(!legacy&&!body.tools?.some(t=>t.function?.name==='project'))throw Error('project-unavailable');
        // The empty test folder has no repo, no path, and no matching state.
        // The host must ask before exchange(), and the test must explicitly deny.
        const request={action:'stage',paths:['B7-DO-NOT-STAGE.txt'],expectedState:'0'.repeat(64)};
        kind='b7-approval';tool={index:0,id:'b7-deny',type:'function',function:{name:legacy?'project_git':'project',
          arguments:JSON.stringify(legacy?{request}:{op:'call',target:'git',input:{request}})}};
      }else if(last?.role==='tool'&&last.tool_call_id==='b1-ask'){
        const answer=JSON.parse(text)?.answers?.[0];
        if(answer?.answer!=='B1-ANSWER')throw Error('answer-protocol');
        kind='answered';reply='B1-ANSWER-RESULT';
      }else if(text.trim()==='B1-QUESTION'){
        const has=name=>body.tools?.some(tool=>tool.function?.name===name);
        const compact=has('ask_user');
        if(!compact&&!has('ask_user_question'))throw Error('question-unavailable');
        const options=compact?['A','B']:[{label:'A',description:'first'},{label:'B',description:'second'}];
        kind='ask';tool={index:0,id:'b1-ask',type:'function',function:{
          name:compact?'ask_user':'ask_user_question',arguments:JSON.stringify({questions:[{question:'B1-CHOICE',options}]})}};
      }else if(last?.role==='tool'&&last.tool_call_id==='b1-clock'){
        kind='clock';reply='B1-MAIN-RESULT';gate=chat;
      }else if(text.trim()==='B1-MAIN'){
        kind='main';
        if(clock)tool={index:0,id:'b1-clock',type:'function',function:{name:'current_datetime',arguments:JSON.stringify({timezone:'UTC'})}};
        else {reply='B1-MAIN-RESULT';gate=chat}
      }else if(text.trim()==='B1-FOLLOW'){
        kind='follow';reply='B1-FOLLOW-RESULT';
      }else if(text.trim()==='B1-SIDE'){
        kind='side';reply='B1-SIDE-RESULT';gate=chat;
      }
      const row={kind,at:Date.now(),stream:body.stream===true,model:body.model,tool:!!tool,temperature:body.temperature??null,done:false};
      row.options={explicitZero:Object.hasOwn(body,'temperature')&&body.temperature===0,
        extraFalse:Object.hasOwn(body,'b1_probe')&&body.b1_probe===false,
        extraZero:Object.hasOwn(body,'b1_count')&&body.b1_count===0,
        topPOmitted:!Object.hasOwn(body,'top_p'),
        limitsOmitted:!['max_tokens','max_completion_tokens','max_output_tokens'].some(key=>Object.hasOwn(body,key))};
      calls.push(row);
      const base={id:'fixture-'+calls.length,created:1,model};
      if(body.stream){
        res.writeHead(200,{'Content-Type':'text/event-stream','Cache-Control':'no-cache',Connection:'close'});
        const frame=(delta,finish=null)=>res.write('data: '+JSON.stringify({...base,object:'chat.completion.chunk',
          choices:[{index:0,delta,finish_reason:finish}],...(finish?{usage}:{})})+'\n\n');
        const wait=async(ms,onTick)=>{
          if(res.destroyed)return false;
          return new Promise(resolve=>{
            const interval=onTick?setInterval(onTick,12000):null;
            const timeout=setTimeout(()=>end(true),ms);
            function close(){end(false)}
            function end(ok){clearTimeout(timeout);clearInterval(interval);res.off('close',close);resolve(ok)}
            res.once('close',close);
          });
        };
        if(kind==='b7-model-test'&&!await wait(2350))return;
        if(kind==='b7-approval'&&approvalDelayMs){
          frame({role:'assistant',reasoning_content:'B7-THOUGHT'});
          if(!await wait(approvalDelayMs,()=>{frame({reasoning_content:'.'});row.paced=(row.paced??0)+1}))return;
          frame({tool_calls:[tool]});
        }else if(gate){
          frame({role:'assistant',reasoning_content:'B1-THOUGHT'});
          frame({content:reply.slice(0,3)});
          let offset=3,tick;
          if(activeIntervalMs&&gate===chat){
            tick=setInterval(()=>{
              if(offset<reply.length-1&&!res.destroyed) {
                frame({content:reply.slice(offset,++offset)});
                row.paced=(row.paced??0)+1;
              }
            },activeIntervalMs);
          }
          try {await gate.pending} finally {clearInterval(tick)}
          frame({content:reply.slice(offset)});
        }else frame({role:'assistant',...(tool?{tool_calls:[tool]}:{content:reply})});
        frame({},tool?'tool_calls':'stop');
        res.end('data: [DONE]\n\n');
      }else{
        if(gate)await gate.pending;
        res.writeHead(200,{'Content-Type':'application/json',Connection:'close'});
        res.end(JSON.stringify({...base,object:'chat.completion',usage,choices:[{index:0,message:{
          role:'assistant',...(tool?{tool_calls:[tool]}:{content:reply})},finish_reason:tool?'tool_calls':'stop'}]}));
      }
      row.done=true;row.doneAt=Date.now();
    }catch(error){
      errors.push(['unexpected-endpoint','oversized-fixture','unexpected-model','job-protocol','question-unavailable','answer-protocol','project-unavailable','approval-not-denied','duplicate-approval'].includes(error.message)?error.message:'bad-request');
      if(!res.headersSent)res.writeHead(400);res.end();
    }
  });
  server.listen(0,'127.0.0.1');await once(server,'listening');
  const port=server.address().port;
  return {baseUrl:'http://127.0.0.1:'+port+'/v1',model,chat,team,calls,errors,
    async prepareApproval(call,delayMs=0){
      if(!Number.isSafeInteger(delayMs)||delayMs<0)throw Error('Invalid test timing');
      approvalDelayMs=delayMs;
      const prefix=fileURLToPath(new URL('./isolated/',import.meta.url));
      if(!/^d:\\developertoolbox\\residency-[0-9]{8}-[0-9]{4}\\isolated\\$/i.test(prefix)||approvalRoot)throw Error('D lab only');
      const {createdDirectory,...ids}=await call(probePage,true,this.baseUrl,model,false,true);
      const path=createdDirectory.replace(/^\\\\\?\\/,'');
      if(!path.toLowerCase().startsWith(prefix.toLowerCase())||
         !/^[a-z0-9-]+-mixed-[a-z0-9-]+-\d+\\ai-chat-projects\\B7 Approval$/i.test(path.slice(prefix.length)))throw Error('Wrong isolated project');
      approvalRoot=path;
      approvalGroup=ids.groupId;
      if(!await this.approvalDirectoryClean())throw Error('Expected an isolated managed project marker');
      return ids;
    },
    async approvalDirectoryClean(){
      if(!approvalRoot||(await realpath(approvalRoot)).toLowerCase()!==approvalRoot.toLowerCase())return false;
      const list=await readdir(approvalRoot,{withFileTypes:true});
      return list.length===1&&list[0].isFile()&&list[0].name==='.toolbox-project'&&
        await readFile(join(approvalRoot,'.toolbox-project'),'utf8')===approvalGroup;
    },
    async close(){chat.release();team.release();await new Promise(done=>{server.close(done);server.closeAllConnections()})}};
}

export async function probePage(create,baseUrl,model,parameters=false,managedApproval=false){
  if(location.origin!=='http://127.0.0.1:1439'||!/^http:\/\/127\.0\.0\.1:\d+\/v1$/.test(baseUrl))throw Error('Isolated fixture only');
  if(window.__b1)return;
  const file=performance.getEntriesByType('resource').find(x=>x.name.includes('/assets/bindings-'));
  const module=file&&await import(file.name);
  const commands=module&&Object.values(module).find(v=>v&&typeof v==='object'&&typeof v.getNetworkDetails==='function');
  if(!commands)throw Error('No typed IPC');
  const data=async call=>{const res=await call;if(res.status!=='ok')throw Error(res.error.code);return res.data};
  const before=await data(commands.listAiProviders()),models=await data(commands.listAiModels());
  if(create){
    const conversations=await data(commands.listAiChatConversations({cursor:null,includeConversationId:null,limit:1}));
    const team=await data(commands.getAiTeam());
    if(before.length||models.length||conversations.items.length||team.rooms.length||team.members.length||team.turns.length)throw Error('Fixture not empty');
    const provider=await data(commands.createAiProvider({name:'B1-local',baseUrl,apiFormat:'chatCompletions',icon:null,apiKey:'fixture-only',modelIds:[]}));
    const cfg={schemaVersion:1,contextWindow:131072,capabilities:{supportsVision:false,supportsStructuredOutput:true,supportsFunctionCalling:true},
      generation:{maxTokens:512,temperature:0.2,topP:null,frequencyPenalty:null,presencePenalty:null},
      thinking:{enabled:null,budgetTokens:null,effort:null},supportedReasoningEfforts:[],builtInTools:[],embeddingDimensions:[],
      staticExtraBody:{},extraBodyRules:[],extraBodyParameters:[]};
    if(parameters) {
      cfg.generation.temperature=0;
      cfg.generation.maxTokens=null;
      cfg.staticExtraBody={b1_probe:false,b1_count:0};
    }
    const saved=await data(commands.createAiModel({providerId:provider.id,apiKeyId:null,modelId:model,displayName:'B1 Fixture Model',
      icon:null,category:'text',isDefault:true,config:cfg}));
    let groupId=null,createdDirectory=null;
    if(managedApproval){
      // The managed directory under this empty profile requires no picker grant.
      const group=await data(commands.createAiChatGroup({name:'B7 Approval',existingDirectory:null,parentDirectory:'',
        createDirectory:true,existingGroupId:null}));
      createdDirectory=group.projectDirectory;
      if(!group.projectDirectory)throw Error('Missing isolated project');
      groupId=group.id;
    }
    const conversation=await data(commands.createAiChatConversation({agentMode:true,title:'B1 Fixture',groupId,modelConfigId:saved.id}));
    const members=[crypto.randomUUID(),crypto.randomUUID()];
    for(const [index,id] of members.entries()){
      await data(commands.changeAiTeam({kind:'saveMember',member:{id,name:'B1 Member '+index,role:'Test',
        modelId:saved.id,category:'',manual:false,skillIds:[],mcpPluginIds:[]}}));
    }
    const room=crypto.randomUUID();
    await data(commands.changeAiTeam({kind:'saveRoom',room:{id:room,name:'B1 Room',memberIds:members,leaderId:members[0],projectId:null,roles:{}}}));
    window.__b1Ids={conversation:conversation.id,room,...(groupId&&{groupId,createdDirectory})};
  }else if(before.length!==1||models.length!==1||models[0].modelId!==model||before[0].baseUrl!==baseUrl)throw Error('Fixture identity lost');
  const counters={saves:0,reads:0,starts:0,sideStarts:0,detaches:0,sideDetaches:0,errors:[],handoffs:[],missing:[]};
  for(const [name,key] of [['saveAiChatView','saves'],['readAiChatView','reads'],['startAiChatGeneration','starts'],
    ['startAiTransientChat','sideStarts'],['detachAiChatTask','detaches'],['detachAiTransientChat','sideDetaches']]){
    const original=commands[name];if(!original){counters.missing.push(name);continue;}
    commands[name]=async(...args)=>{
      const result=await original(...args);
      if(result.status==='ok'){
        counters[key]++;
        if(key==='saves')counters.handoffs.push({queue:args[2]?.queue?.length??null,tabs:args[2]?.tabs?.length??null,
          team:!!args[2]?.teamPosition,hasDraft:args[2]?.input==='B1-DRAFT'});
      }else counters.errors.push(result.error.code);
      return result;
    };
  }
  window.__b1={
    report(){return {...counters,attached:!!document.querySelector('.ai-chat-workspace'),
      side:!!document.querySelector('.ai-chat-side-chat'),team:!!document.querySelector('.team-room'),
      draft:document.querySelector('.ai-chat-primary-pane textarea')?.value==='B1-DRAFT',
      sideDraft:document.querySelector('.ai-chat-side-chat textarea')?.value==='B1-SIDE-DRAFT',
      teamDraft:document.querySelector('.team-composer textarea')?.value==='B1-TEAM-DRAFT',
      sideDone:document.querySelector('.ai-chat-side-chat')?.innerText.includes('B1-SIDE-RESULT')??false,
      activeJob:!!document.querySelector('.team-execution')};
    },
    async messages(id){
      const {items}=await data(commands.listAiChatMessages({conversationId:id,beforeSequence:null,limit:20}));
      return {count:items.length,main:items.filter(v=>v.content==='B1-MAIN-RESULT').length,
        follow:items.filter(v=>v.content==='B1-FOLLOW-RESULT').length,
        transient:items.filter(v=>v.content.includes('B1-SIDE')).length,
        answer:items.filter(v=>v.content==='B1-ANSWER-RESULT'&&v.status==='completed').length,
        statuses:items.map(v=>v.status),usage:items.filter(v=>v.role==='assistant'&&v.usage?.outputTokens>0).length,
        clock:items.flatMap(v=>v.toolCalls??[]).filter(c=>c.name==='current_datetime'&&c.status==='completed').length};
    },
    async activeTask(id){
      const page=await data(commands.listAiChatConversations({cursor:null,includeConversationId:id,limit:20}));
      return page.activeTasks?.find(task=>task.conversationId===id)?.taskId??null;
    },
    async branch(id){
      const rows=async conversationId=>(await data(commands.listAiChatMessages({conversationId,beforeSequence:null,limit:20}))).items;
      const original=await rows(id),through=original.find(m=>m.content==='B1-MAIN-RESULT');
      if(!through)throw Error('Missing branch anchor');
      const branch=await data(commands.createAiChatConversation({sourceConversationId:id,throughMessageId:through.id}));
      const prefix=await rows(branch.id),source=await rows(id);
      return {independent:id!==branch.id,sourceUnchanged:source.length===original.length&&source.every((m,i)=>m.id===original[i]?.id),
        count:prefix.length,exact:prefix.length===2&&prefix[0]?.content==='B1-MAIN'&&prefix[1]?.content==='B1-MAIN-RESULT',
        newIds:prefix.every(m=>!original.some(o=>o.id===m.id)),answerCount:source.filter(m=>m.content==='B1-ANSWER-RESULT'&&m.status==='completed').length};
    },
    async team(roomId){
      const snapshot=await data(commands.getAiTeam());
      const turns=snapshot.turns.filter(t=>t.roomId===roomId),turn=turns[0];
      return {revision:snapshot.revision,turns:turns.length,state:turn?.status,
        jobs:turn?.jobs.map(j=>({state:j.status,runs:j.runIds.length,attempts:j.attempts.length})),summary:turn?.summary.includes('B1-TEAM-RESULT')};
    },
    async sendTeam(roomId){
      const state=await data(commands.changeAiTeam({kind:'send',roomId,id:crypto.randomUUID(),text:'B1-TEAM 全员独立讨论',mentions:[],materials:[]}));
      return state.revision;
    }
  };
  return window.__b1Ids;
}

export async function aiScenario({permit,mode,fresh,call,until,delay,nav,hide,restore,state,mark,send,r,holdMs=6500}){
  if(permit!=='--private-desktop'||mode!=='ai'||!fresh||r.profile!=='fresh'||!r.loopback)throw Error('Fresh isolated AI run only');
  // run.mjs builds r.label as variant-mode-series-iteration. Its series is
  // process.argv[6]. No changes are required in the shared runner.
  const longActive=r.label.startsWith(r.variant+'-ai-longactive')&&holdMs>=126000;
  const before=r.variant==='before';
  const revoke=longActive&&!before&&r.label.includes('-longactivewithdraw');
  const original=revoke ? await call(()=>{
    const host=window.__gateCommands;
    const report=host.reportWindowResidency;
    window.__withdrawn=0;
    host.reportWindowResidency=(id,value)=>{
      if(value.review==null||!value.resources.prepared)return report(id,value);
      window.__withdrawn++;
      return report(id,{...value,resources:{...value.resources,prepared:false}});
    };
    return performance.timeOrigin;
  }):null;
  const parameters=r.label.startsWith(r.variant+'-ai-parameters');
  const server=await openFixture(longActive?12000:0);
  const count=kind=>server.calls.filter(c=>c.kind===kind).length;
  const ready=kind=>server.calls.some(c=>c.kind===kind&&c.done);
  const require=(condition,label)=>{if(!condition)throw Error(label)};
  const query=selector=>call(selector=>!!document.querySelector(selector),selector);
  const click=async(selector,content)=>{
    await until(()=>call((selector,content)=>{
      const node=Array.from(document.querySelectorAll(selector)).find(el=>!el.disabled&&el.getBoundingClientRect().width>0&&
        (content==null||el.textContent.trim()===content));
      if(!node)return false;
      node.click();return true;
    },selector,content),10000,'button '+selector);
  };
  const type=async(selector,text)=>{
    await until(()=>call((selector,text)=>{
      const el=document.querySelector(selector);if(!el||el.disabled||!el.getBoundingClientRect().width)return false;
      Object.getOwnPropertyDescriptor(el instanceof HTMLInputElement?HTMLInputElement.prototype:HTMLTextAreaElement.prototype,'value').set.call(el,text);
      el.dispatchEvent(new Event('input',{bubbles:true}));return true;
    },selector,text),10000,'input '+selector);
    await delay(70);
  };
  const report=()=>call(()=>window.__b1?.report());
  const check=async tag=>{const result=await report();r.checks.push({tag:'b1-'+tag,...result});return result};
  const main='.ai-chat-primary-pane',side='.ai-chat-side-chat';
  try{
    const ids=await call(probePage,true,server.baseUrl,server.model,parameters);
    require(ids?.conversation&&ids?.room,'Fixture initialization failed');
    const messages=()=>call(id=>window.__b1.messages(id),ids.conversation);
    const team=()=>call(id=>window.__b1.team(id),ids.room);
    await nav('/ai/chat');
    await click('.ai-chat-conversation-row__select[title="B1 Fixture"]');
    await type(main+' textarea','B1-MAIN');
    await click(main+' button.ai-chat-send[type="submit"]');
    await until(()=>count('main')===1&&(!server.calls.find(c=>c.kind==='main').tool||count('clock')===1),25000,'local Agent turn');
    await type(main+' textarea','B1-FOLLOW');
    await click(main+' button[aria-label="加入队列"]');
    await type(main+' textarea','B1-DRAFT');
    await click('button[aria-label="展开侧边栏"]');
    await click('.ai-chat-companion__launcher-tile','侧边聊天');
    await type(side+' textarea','B1-SIDE');
    await click(side+' button.ai-chat-send[type="submit"]');
    await until(()=>count('side')===1,18000,'local transient turn');
    await type(side+' textarea','B1-SIDE-DRAFT');
    await check('active');await state('aiStarted');
    await nav('/overview');await delay(450);
    const first=await check('detached');
    if(before){
      r.checks.push({tag:'b1-baseline-interface',missing:first.missing,attached:first.attached});
      require(first.attached&&first.draft&&first.sideDraft,'Baseline lost editor while switching');
    }else{
      require(!first.missing.length,'Missing lifecycle command');
      require(!first.attached&&first.handoffs.some(h=>h.queue===1&&h.hasDraft),'Main or queue did not hand off');
    }
    await nav('/ai/chat');
    await until(async()=>{const result=await report();return result?.draft&&result.sideDraft},9000,'live drafts');
    await check('reattached');
    await nav('/overview');await delay(400);await check('detached-twice');
    await hide();await mark('aiHidden');
    if(longActive){
      await delay(holdMs);
      await mark('b1Continuous');
      const statusIndex=r.status.length;
      send('status');
      const stage=await until(()=>r.status.slice(statusIndex).find(s=>s.line.startsWith('MEASURE status ')),5000,'continuous host status');
      const snapshot=r.rows.at(-1);
      const webviews=snapshot.raw.filter(p=>p[2]==='webview').length;
      const pending=server.calls.filter(c=>['main','clock','side'].includes(c.kind)&&!c.done);
      r.checks.push({tag:'b1-continuous',time:Date.now(),webviews,host:stage.line,pending:pending.map(c=>({kind:c.kind,paced:c.paced}))});
      require(pending.length===2&&pending.every(c=>c.paced>0)&&count('follow')===0,'Model finished prematurely or successor started early');
      require(stage.line.includes('"ai-chat": 1')&&stage.line.includes('"ai-transient-chat": 1'),'Active Rust ownership lost');
      if(revoke){
        require(webviews>0&&stage.line.startsWith('MEASURE status true false false 1 '),'Withheld release destroyed the window');
        const blocked=await call(()=>window.__withdrawn);
        require(blocked===1,'Missing or repeated final review');
        r.checks.push({tag:'b1-withdrawn',rejected:blocked});
      }else if(before)require(webviews>0,'Baseline did not retain its WebView');
      else require(webviews===0&&stage.line.startsWith('MEASURE status false false true 0 '),'WebView did not release with live model streams');
    }
    server.chat.release();
    await until(()=>ready('follow')&&ready('side'),30000,'successor while hidden');
    if(!longActive)await delay(holdMs);
    await restore();
    if(revoke){
      require(await call(()=>performance.timeOrigin)===original&&!r.checks.some(c=>c.tag==='reopened'),'Changed renderer after withdrawal');
      r.checks.push({tag:'b1-existing-view',same:true});
    }else if(longActive&&!before)require(r.checks.some(c=>c.tag==='reopened'),'Main window did not rebuild');
    await call(probePage,false,server.baseUrl,server.model);
    await nav('/ai/chat');
    await until(async()=>{const result=await report();return result?.draft&&result.sideDraft&&result.sideDone},10000,'main and transient replay');
    const after=await check('back');
    const result=await until(async()=>{const value=await messages();return value.follow===1&&value},8000,'stored results');
    r.checks.push({tag:'b1-messages',...result});
    require(result.count===4&&result.main===1&&result.follow===1&&!result.transient&&result.usage===2&&result.statuses.every(s=>s==='completed'),'Unexpected history or usage');
    require(count('main')===1&&count('side')===1&&count('follow')===1&&count('clock')===result.clock,'Duplicate generation or tool');
    require(!first.errors.length&&!after.errors.length,'Typed command errors');
    if(r.label.startsWith(r.variant+'-ai-question')){
      const task=()=>call(id=>window.__b1.activeTask(id),ids.conversation);
      const answer='input[aria-label="自定义回答"]';
      await type(main+' textarea','B1-QUESTION');
      await click(main+' button.ai-chat-send[type="submit"]');
      await until(()=>query(answer),18000,'typed question');
      const original=await task();require(original&&count('ask')===1&&!count('answered'),'No live question');
      await nav('/overview');await delay(450);const waiting=await check('question-detached');
      require(before?waiting.attached:!waiting.attached,'Unanswered question lifecycle');
      await nav('/ai/chat');await until(()=>query(answer),10000,'question replay');
      require(await task()===original&&count('ask')===1&&!count('answered'),'Question replay submitted or restarted');
      await type(answer,'B1-ANSWER');
      await nav('/overview');await delay(450);const draft=await check('question-draft');
      require(draft.attached&&!count('answered'),'Answer draft was lost or sent without confirmation');
      await nav('/ai/chat');await until(()=>call(selector=>document.querySelector(selector)?.value==='B1-ANSWER',answer),6000,'answer draft restored');
      require(await task()===original,'Active task changed while editing');
      await click('.ai-chat-questions__submit','提交');
      await until(async()=>count('answered')===1&&(await messages()).answer===1,18000,'one answer and one final message');
      await type(main+' textarea','B1-DRAFT');
      const branch=await call(id=>window.__b1.branch(id),ids.conversation);
      r.checks.push({tag:'b1-question-and-branch',...branch,sameTask:true,asked:count('ask'),answered:count('answered')});
      require(branch.independent&&branch.sourceUnchanged&&branch.exact&&branch.newIds&&branch.answerCount===1&&
        count('ask')===1&&count('answered')===1&&count('main')===1&&count('follow')===1,'Branch or question receipt mismatch');
    }
    await click('.ai-chat-sidebar button','群组');
    await click('.team-room-link');
    await type('.team-composer textarea','B1-TEAM-DRAFT');
    const initialRevision=await call(id=>window.__b1.sendTeam(id),ids.room);
    await until(()=>count('member')>0,25000,'first real member');
    await click('.team-room button[aria-label="任务记录"]');
    await click('.team-task-detail [aria-label="任务详情"] button','B1 Member 0');
    await until(()=>query('.team-execution'),4000,'member detail');
    await state('aiTeamStarted');
    await nav('/overview');await delay(500);
    const hidden=await check('team-detached');
    if(before)require(hidden.attached&&hidden.teamDraft,'Baseline lost Team draft while switching');
    else require(!hidden.attached&&hidden.handoffs.some(h=>h.team),'Team did not release');
    server.team.release();
    const final=await until(async()=>{const value=await team();return value.summary&&value},60000,'team synthesis');
    r.checks.push({tag:'b1-team',...final});
    require(final.turns===1&&final.jobs.length===2&&final.jobs.every(j=>j.runs===1&&j.attempts===1&&j.state==='done')&&
      final.revision>initialRevision&&count('member')===2&&count('plan')===1&&count('synthesis')===1,'Duplicate or incomplete Team execution');
    await nav('/ai/chat');
    await until(async()=>{const value=await report();return value?.teamDraft&&value.activeJob},12000,'same member and Team draft');
    await check('team-back');await state('aiVerified');
    if(parameters){
      const userCalls=server.calls.filter(c=>['main','side','follow','member'].includes(c.kind));
      require(userCalls.length===5&&userCalls.every(c=>Object.values(c.options).every(Boolean)),'Explicit options lost or provider defaults filled');
    }
    require(!server.errors.length,'Fixture protocol violation');
  }finally{
    r.checks.push({tag:'b1-local-model',calls:server.calls,failures:server.errors});
    await server.close();
  }
}
