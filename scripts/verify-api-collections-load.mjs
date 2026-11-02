// Local-only owned transport, lifecycle and Windows resource acceptance.
import assert from 'node:assert/strict';
import {createServer} from 'node:http';
import {createHash,randomUUID} from 'node:crypto';
import {readFileSync,writeFileSync,unlinkSync} from 'node:fs';
import {join} from 'node:path';
import {powershell} from './verify-api-collections-consistency.mjs';
function frame(op,data){let head;if(data.length<126)head=Buffer.from([128|op,data.length]);else if(data.length<=65535){head=Buffer.alloc(4);head[0]=128|op;head[1]=126;head.writeUInt16BE(data.length,2);}else{head=Buffer.alloc(10);head[0]=128|op;head[1]=127;head.writeBigUInt64BE(BigInt(data.length),2);}return Buffer.concat([head,data]);}
async function network(){
  const sockets=new Set();let frames=0,requests=0;
  const server=createServer((req,res)=>{requests++;assert.ok(requests<=256);req.resume();if(req.url.startsWith('/stall')){res.writeHead(200,{'Content-Type':'text/plain'});res.flushHeaders();return;}res.setHeader('Connection','close');res.setHeader('Content-Type','text/plain');res.end('local fixture');});
  server.on('connection',socket=>{assert.ok(sockets.size<12);sockets.add(socket);socket.on('error',()=>{});socket.on('close',()=>sockets.delete(socket));});
  server.on('upgrade',(req,socket,initial)=>{
    const accept=createHash('sha1').update(req.headers['sec-websocket-key']+'258EAFA5-E914-47DA-95CA-C5AB0DC85B11').digest('base64');socket.write(`HTTP/1.1 101 Switching Protocols\r\nUpgrade: websocket\r\nConnection: Upgrade\r\nSec-WebSocket-Accept: ${accept}\r\n\r\n`);let pending=Buffer.from(initial);
    socket.on('data',bytes=>{pending=Buffer.concat([pending,bytes]);assert.ok(pending.length<=1048576+65550);while(pending.length>=2){assert.ok(pending[1]&128);let n=pending[1]&127,offset=2;if(n===127){if(pending.length<10)return;n=Number(pending.readBigUInt64BE(2));offset=10;}else if(n===126){if(pending.length<4)return;n=pending.readUInt16BE(2);offset=4;}assert.ok(n<=1048576);if(pending.length<offset+4+n)return;const op=pending[0]&15,key=pending.subarray(offset,offset+4),data=Buffer.from(pending.subarray(offset+4,offset+4+n));for(let i=0;i<n;i++)data[i]^=key[i%4];pending=pending.subarray(offset+4+n);if(op===8){socket.end(frame(8,data));return;}if(op===1||op===2){frames++;assert.ok(frames<=256);const reply=frame(op,data);assert.ok(socket.writableLength+reply.length<=2097166);socket.write(reply);}}});
  });
  await new Promise(r=>server.listen(0,'127.0.0.1',r));return {port:server.address().port,sockets,get frames(){return frames;},get requests(){return requests;},async close(){for(const socket of sockets)socket.destroy();await new Promise(r=>server.close(r));}};
}
function timingSnapshot(){
  const entries=performance.getEntriesByType('measure');let reactMeasures=0;
  for(const entry of entries){const meta=entry.detail?.devtools;if(meta?.track==='Components ⚛'||meta?.trackGroup==='Scheduler ⚛')reactMeasures++;}
  return {marks:performance.getEntriesByType('mark').length,measures:entries.length,reactMeasures};
}
// The controller uses real UI actions with the debugger detached. A separate
// bounded loopback connection gates Windows-only process/resource sampling.
async function repeatCyclesInPage(nodes,bridge,timings){
  const state=window.__collectionLoad;
  const pause=milliseconds=>new Promise(resolve=>setTimeout(resolve,milliseconds));
  async function until(predicate){const deadline=Date.now()+30000;while(!predicate()){if(state.cyclesCancelled)throw new Error('cycle controller cancelled');if(Date.now()>deadline)throw new Error('page cycle condition timed out');await pause(30);}}
  async function open(node){
    const input=document.querySelector('.collection-sidebar-tools input[type=search]');
    Object.getOwnPropertyDescriptor(HTMLInputElement.prototype,'value').set.call(input,node.name);input.dispatchEvent(new Event('input',{bubbles:true}));
    const selector=`.collection-tree-title[data-node-id="${node.id}"]`;
    await until(()=>!!document.querySelector(selector));document.querySelector(selector).click();
    await until(()=>!!document.querySelector(`.collection-tab[data-node-id="${node.id}"][data-selected=true]`));
  }
  async function close(node){const selector=`.collection-tab[data-node-id="${node.id}"]`;document.querySelector(selector+' .icon-button').click();await until(()=>!document.querySelector(selector));}
  const notify=async value=>{const response=await fetch(bridge,{method:'POST',body:JSON.stringify(value),credentials:'omit',cache:'no-store'});if(!response.ok)throw new Error('owned cycle bridge failed');};
  try{
    for(let cycle=1;cycle<=30;cycle++){
      if(state.cyclesCancelled)throw new Error('cycle controller cancelled');
      const begin=performance.now();await open(nodes.http);
      await until(()=>!!document.querySelector('[aria-label="发送请求"]')&&!document.querySelector('[aria-label="发送请求"]').disabled);document.querySelector('[aria-label="发送请求"]').click();
      // Response headers prove the real fixture received this request, while its
      // deliberately unfinished body keeps it active until the tab is closed.
      await until(()=>state.notice?.executions.some(x=>x.nodeId===nodes.http.id&&x.state==='receiving'&&x.status===200));await close(nodes.http);
      await open(nodes.ws);await until(()=>!!document.querySelector('[aria-label="连接 WebSocket"]')&&!document.querySelector('[aria-label="连接 WebSocket"]').disabled);document.querySelector('[aria-label="连接 WebSocket"]').click();
      await until(()=>document.querySelector('.collection-ws-response strong')?.textContent==='已连接');document.querySelector('[aria-label="发送 WebSocket 消息"]').click();
      await until(()=>document.querySelector('.collection-ws-response').textContent.includes('接收 1'));await close(nodes.ws);
      await notify({type:'sample',cycle,uiMs:Math.round(performance.now()-begin),timings:timings()});
    }
    await notify({type:'done'});
  }catch(error){await notify({type:'error',message:error.message}).catch(()=>undefined);}
}
async function repeatedCycles(h,http,ws,net,sample,cycles,until){
  let resolve,reject,inFlight=null,seen=0,lastRequests=net.requests,lastFrames=net.frames;
  const done=new Promise((yes,no)=>{resolve=yes;reject=no;});done.catch(()=>undefined);
  const started=Date.now(),timer=setTimeout(()=>reject(new Error('cycle controller exceeded its four minute budget')),240000);
  const sockets=new Set(),path='/'+randomUUID();
  const server=createServer((request,response)=>{
    response.setHeader('Access-Control-Allow-Origin','http://127.0.0.1:1420');response.setHeader('Cache-Control','no-store');response.setHeader('Connection','close');
    if(request.url!==path||request.method!=='POST'){response.writeHead(404).end();return;}
    let body='';request.on('data',bytes=>{body+=bytes;if(body.length>1024)request.destroy();});
    request.on('end',()=>{
      let value;try{value=JSON.parse(body);}catch(error){response.writeHead(400).end();reject(error);return;}
      if(value.type==='ready'){response.writeHead(204).end();return;}
      if(value.type==='done'){response.writeHead(204).end();seen===30?resolve():reject(new Error('cycle controller finished before 30 samples'));return;}
      if(value.type==='error'){response.writeHead(204).end();reject(new Error(value.message));return;}
      if(value.type!=='sample'||inFlight||value.cycle!==seen+1||value.cycle>30){response.writeHead(409).end();reject(new Error('cycle bridge admission exceeded'));return;}
      inFlight=(async()=>{
        await until(()=>net.sockets.size===0);assert.ok(net.requests>lastRequests&&net.frames>lastFrames,'each cycle reaches both real transport fixtures');lastRequests=net.requests;lastFrames=net.frames;
        assert.ok(Number.isInteger(value.timings?.reactMeasures)&&value.timings.reactMeasures<=1024,'the development User Timing buffer stays within its app-owned budget');
        const s=await sample(`cycle-${value.cycle}`);s.timings=value.timings;cycles.push([value.cycle,Date.now()-started,s.main.handles,s.main.threads,s.main.private,s.total.processes,s.total.handles,s.total.threads,s.total.private,s.total.working,s.total.gdi,s.total.user,s.total.cpuTicks,value.uiMs,s.main.privateWorking,s.total.privateWorking,s.timings.reactMeasures,s.timings.measures]);seen++;
        if(seen%10===0)console.log(`CYCLE_PROGRESS=${seen}/30`);
        response.writeHead(204).end();
      })().catch(error=>{response.writeHead(500).end();reject(error);}).finally(()=>{inFlight=null;});
    });
  });
  server.on('connection',socket=>{assert.ok(sockets.size<2);sockets.add(socket);socket.on('error',()=>{});socket.on('close',()=>sockets.delete(socket));});
  await new Promise(r=>server.listen(0,'127.0.0.1',r));const bridge=`http://127.0.0.1:${server.address().port}${path}`;
  try{
    assert.equal(await h.evaluate(`fetch(${JSON.stringify(bridge)},{method:'POST',body:'{"type":"ready"}',credentials:'omit'}).then(r=>r.status)`),204);
    await h.cdp('Runtime.evaluate',{expression:`window.__collectionLoad.cyclesTask=(${repeatCyclesInPage.toString()})(${JSON.stringify({http,ws})},${JSON.stringify(bridge)},${timingSnapshot.toString()})`,awaitPromise:false,returnByValue:false,objectGroup:'collection-cycles'});
    await h.disconnectCdp();
    await done;
  }finally{
    clearTimeout(timer);
    try{
      await h.connectCdp();
      await h.evaluate('(async()=>{const state=window.__collectionLoad;state.cyclesCancelled=true;await state.cyclesTask;delete state.cyclesTask;delete state.cyclesCancelled;})()').catch(()=>undefined);
    }finally{
      await inFlight;for(const socket of sockets)socket.destroy();await new Promise(r=>server.close(r));
      if(h.socket.readyState===1)await h.cdp('Runtime.releaseObjectGroup',{objectGroup:'collection-cycles'}).catch(()=>undefined);
    }
  }
}
export async function loadAcceptance(h,requestId,folder,pid,round){
  const {command,evaluate,wait,click,text,delay,pass,cdp}=h;
  const base=await command('getApiCollectionDefinition',[requestId]),root=base.ancestors[0];assert.ok(root.name.startsWith('接口集合验收-'));
  const net=await network(),snapshots=[],cycles=[],http=[],ws=[];let instrumented=false,exitWatch=null;
  const exitSignal=join(folder,`r${round}-exit.signal`),readyFile=join(folder,`r${round}-exit.ready`);
  async function sample(label,context=false,known=[]){const raw=await powershell(join(folder,'measure.ps1'),['-ApplicationPid',String(pid),...(context?['-Context']:[]),...(known.length?['-KnownIds',known.join(',')]:[])]);const value=JSON.parse(raw.trim());value.label=label;if(h.socket.readyState===1){value.heap=await cdp('Runtime.getHeapUsage');value.dom=await cdp('Memory.getDOMCounters');value.timings=await evaluate(`(${timingSnapshot.toString()})()`);assert.ok(value.timings.reactMeasures<=1024,'development timing budget');if(label.includes('collected')||label.includes('purged'))value.styles=await evaluate(`({sheets:[...document.styleSheets].slice(0,128).map(sheet=>{try{return {source:sheet.ownerNode?.getAttribute('data-vite-dev-id')?.split('/').at(-1)??sheet.ownerNode?.getAttribute('data-css-hash')??sheet.ownerNode?.tagName??'adopted',rules:sheet.cssRules.length};}catch{return {source:'foreign',rules:0};}}),adopted:document.adoptedStyleSheets.length,styles:document.querySelectorAll('style').length})`);}snapshots.push(value);return value;}
  async function open(node){await text('.collection-sidebar-tools input[type=search]',node.name);await wait(`!!document.querySelector('.collection-tree-title[data-node-id="${node.id}"]')`);await click(`.collection-tree-title[data-node-id="${node.id}"]`);await wait(`!!document.querySelector('.collection-tab[data-node-id="${node.id}"][data-selected=true]')`);}
  async function closeTab(node){if(await evaluate(`!!document.querySelector('.collection-tab[data-node-id="${node.id}"]')`)){await click(`.collection-tab[data-node-id="${node.id}"] .icon-button`);await wait(`!document.querySelector('.collection-tab[data-node-id="${node.id}"]')`);}}
  async function until(check,limit=12000){const end=Date.now()+limit;while(!await check()){assert.ok(Date.now()<end,'owned fixture condition timed out');await delay(30);}}
  try{
    const cold=await sample('before-setup',true);assert.ok(cold.main);assert.ok(!cold.items.some(x=>/^(python|conhost|uv)\.exe$/.test(x.name)),'the native instance begins with no owned Python jobs');
    for(let i=0;i<8;i++){
      const isHttp=i<4,name=`压力 ${isHttp?'HTTP':'WS'} ${isHttp?i+1:i-3}`;const existing=(await command('listApiCollectionNodes',[{parentId:base.node.parentId,offset:0,limit:50}])).items.find(x=>x.name===name);const node=i===0?base.node:existing??await command('createApiCollectionNode',[{id:randomUUID(),parentId:base.node.parentId,kind:isHttp?'http':'websocket',name}]);
      const definition=await command('getApiCollectionDefinition',[node.id]);definition.node.name=`压力 ${isHttp?'HTTP':'WS'} ${isHttp?i+1:i-3}`;definition.url=`${isHttp?'http':'ws'}://127.0.0.1:${net.port}/${isHttp?'stall':'echo'}`;definition.method='GET';
      if(isHttp&&i<2){definition.configuration.script={enabled:true,code:`import os, time\ndef before_request(request):\n    with open(${JSON.stringify(join(folder,`r${round}-runner-${i}.pid`))}, 'w', encoding='ascii') as output:\n        output.write(str(os.getpid()))\n    time.sleep(8)\n    return request\n`};}
      if(!isHttp){definition.websocket.message.format='text';definition.websocket.message.text.text='cycle-message';}
      const saved=await command('saveApiCollectionDefinition',[{nodeId:node.id,expectedRevision:definition.node.revision,name:definition.node.name,method:definition.method,url:definition.url,configuration:definition.configuration,http:definition.http,websocket:definition.websocket??null}]);(isHttp?http:ws).push(saved);
    }
    await open(http[0].node);
    await evaluate(`(async()=>{const {commands}=await import('/src/lib/ipc/bindings.ts');const state=window.__collectionLoad={original:commands.subscribeApiCollectionRequests,acknowledge:commands.acknowledgeApiCollectionRequests,reconnect:true,channels:[],owner:null,notice:null};commands.acknowledgeApiCollectionRequests=(owner,sequence)=>{if(state.reconnect){state.reconnect=false;return Promise.resolve({status:'error',error:{code:'collection.channel_closed',message:'验收通道重连',requestId:crypto.randomUUID(),retryable:true}});}return state.acknowledge(owner,sequence);};commands.subscribeApiCollectionRequests=async channel=>{const original=channel.onmessage;if(typeof original!=='function')throw new Error('typed channel handler missing');const wrapped=notice=>{state.owner=notice.sessionId;state.notice=notice;original(notice);};state.channels.push({channel,original,wrapped});if(state.channels.length>4)throw new Error('fixture channel budget exceeded');channel.onmessage=wrapped;const result=await state.original(channel);if(result.status==='ok')state.owner=result.data;return result;};})()`);instrumented=true;
    await wait(`[...document.querySelectorAll('.collection-request-address button')].some(e=>e.textContent==='重新连接')`);await evaluate(`[...document.querySelectorAll('.collection-request-address button')].find(e=>e.textContent==='重新连接').click()`);await wait(`!!window.__collectionLoad.owner`);
    for(const definition of [...http,...ws])await closeTab(definition.node);
    for(const definition of [...http,...ws])await open(definition.node);
    const owner=await evaluate('window.__collectionLoad.owner');
    const startHttp=definition=>command('startApiCollectionRequest',[{ownerId:owner,executionId:randomUUID(),nodeId:definition.node.id,expectedRevision:definition.node.revision,method:definition.method,url:definition.url,configuration:definition.configuration,http:definition.http}]);
    const startWs=definition=>command('startApiCollectionWebsocket',[{ownerId:owner,sessionId:randomUUID(),nodeId:definition.node.id,expectedRevision:definition.node.revision,url:definition.url,configuration:definition.configuration,followDebug:false}]);
    async function startHttpLoad(){
      // Environment creation/admission is intentionally exclusive. Start the
      // second runner only after the first has acquired its real runtime lease.
      for(let i=0;i<2;i++)writeFileSync(join(folder,`r${round}-runner-${i}.pid`),'');
      for(let i=0;i<2;i++){
        await startHttp(http[i]);
        await until(()=>{try{return /^\d+$/.test(readFileSync(join(folder,`r${round}-runner-${i}.pid`),'utf8'));}catch{return false;}},20000);
      }
      await Promise.all(http.slice(2).map(startHttp));
      await wait(`window.__collectionLoad.notice?.executions.filter(x=>!['completed','failed','cancelled'].includes(x.state)).length===4`);
    }
    await Promise.all(ws.map(startWs));await wait(`window.__collectionLoad.notice?.websockets.filter(x=>x.state==='connected').length===4`);
    await evaluate(`window.__collectionLoad.payload=btoa('a'.repeat(1048576))`);
    for(let wave=1;wave<=3;wave++){
      await evaluate(`(async()=>{const {commands}=await import('/src/lib/ipc/bindings.ts');const state=window.__collectionLoad;for(const session of state.notice.websockets.filter(x=>x.state==='connected')){const result=await commands.sendApiCollectionWebsocket({ownerId:state.owner,sessionId:session.sessionId,messageId:crypto.randomUUID(),message:{format:'binaryBase64',content:state.payload,file:null}});if(result.status!=='ok')throw new Error(result.error.code);}})()`);
      await wait(`window.__collectionLoad.notice?.websockets.filter(x=>x.state==='connected'&&x.receivedMessages>=${wave}).length===4`);
    }
    await evaluate(`delete window.__collectionLoad.payload`);
    const rings=await evaluate(`window.__collectionLoad.notice.websockets`);assert.ok(rings.every(x=>x.retainedBytes<=4194304&&x.droppedMessages>0));assert.ok(rings.reduce((n,x)=>n+x.retainedBytes,0)<=16777216);pass('four WS message rings enforce their byte limits under repeated real 1 MiB binary echoes');

    await startHttpLoad();
    const load=await sample('full-load');load.metadata=await evaluate(`({http:window.__collectionLoad.notice.executions.map(x=>({nodeId:x.nodeId,state:x.state})),ws:window.__collectionLoad.notice.websockets.map(x=>({nodeId:x.nodeId,state:x.state,retainedBytes:x.retainedBytes,dropped:x.droppedMessages}))})`);assert.equal(load.items.filter(x=>x.name==='python.exe').length,4);assert.ok(load.items.filter(x=>x.name==='conhost.exe').length<=2);const runnerIds=load.items.filter(x=>/^(python|conhost|uv)\.exe$/.test(x.name)).map(x=>x.id);assert.ok(runnerIds.length>=4);pass('four HTTP tasks, four connected WS sessions and two real Python runners coexist within the configured limits');
    for(const d of [...http,...ws])await command('closeApiCollectionRequest',[owner,d.node.id]);
    await until(()=>net.sockets.size===0);const after=await sample('after-full-load');assert.ok(!after.items.some(x=>runnerIds.includes(x.id)));pass('cancelling the combined load releases all real runner descendants and transport sockets');
    for(let i=0;i<2;i++){const d=http[i];d.configuration.script.enabled=false;http[i]=await command('saveApiCollectionDefinition',[{nodeId:d.node.id,expectedRevision:d.node.revision,name:d.node.name,method:d.method,url:d.url,configuration:d.configuration,http:d.http,websocket:null}]);}
    for(const d of [...http,...ws])await closeTab(d.node);
    // Separate retained-heap diagnostics from the natural process-memory samples.
    // This identifies dev-mode/CDP garbage without forcing a GC in each cycle.
    await cdp('HeapProfiler.collectGarbage');await sample('before-cycles-collected');
    // Measure 30 repetitions of the same two editor/transport paths.
    await repeatedCycles(h,http[0].node,ws[0].node,net,sample,cycles,until);
    pass('30 real HTTP and WS tab open/connect/send/close cycles leave no active socket');
    await delay(1000);await sample('after-cycles');
    await cdp('HeapProfiler.collectGarbage');await sample('after-cycles-collected');
    // Restore script-enabled saved definitions and use the same maximal load for exit.
    for(let i=0;i<2;i++){const d=http[i];d.configuration.script.enabled=true;http[i]=await command('saveApiCollectionDefinition',[{nodeId:d.node.id,expectedRevision:d.node.revision,name:d.node.name,method:d.method,url:d.url,configuration:d.configuration,http:d.http,websocket:null}]);}
    for(const d of [...http,...ws])await open(d.node);
    await Promise.all(ws.map(startWs));await wait(`window.__collectionLoad.notice?.websockets.filter(x=>x.state==='connected').length===4`);await startHttpLoad();
    const live=await sample('before-live-exit');const known=live.items.map(x=>x.id);assert.equal(live.items.filter(x=>x.name==='python.exe').length,4);
    assert.equal(await evaluate(`document.querySelectorAll('.collection-tab [aria-label=未保存]').length`),0);
    for(const file of [exitSignal,readyFile])try{unlinkSync(file);}catch(error){if(error.code!=='ENOENT')throw error;}
    exitWatch=powershell(join(folder,'measure.ps1'),['-ApplicationPid',String(pid),'-KnownIds',known.join(','),'-ExitSignal',exitSignal,'-ReadyFile',readyFile]);exitWatch.catch(()=>undefined);
    await until(()=>{try{return readFileSync(readyFile,'utf8')==='ready';}catch{return false;}},12000);
    writeFileSync(exitSignal,'exit');
    const closed=new Promise(resolve=>h.socket.addEventListener('close',resolve,{once:true}));const exitAt=Date.now();const closing=evaluate(`(async()=>{const {commands}=await import('/src/lib/ipc/bindings.ts');const guard=await commands.registerWindowCloseGuard();if(guard.status!=='ok')throw new Error(guard.error.message);return commands.requestApplicationClose(guard.data);})()`);await Promise.race([closing,closed]);await closed;
    const exit=JSON.parse((await exitWatch).trim());assert.equal(exit.allExited,true,'all actual owned process handles signal within three seconds');
    let exited;await until(async()=>{exited=await sample('exit-probe',false,known);return exited.items.length===0;},6000);await until(()=>net.sockets.size===0);pass('normal in-flight application exit releases the native process, WebViews, Python jobs and all fixture sockets');
    const result={round,pid,rootId:root.id,context:cold.context,profile:'debug',cycles,snapshots,exit,confirmationMs:Date.now()-exitAt,columns:['cycle','elapsedMs','nativeHandles','nativeThreads','nativePrivateBytes','allProcesses','allHandles','allThreads','allPrivateBytes','allWorkingBytes','gdi','user','cpuTicks','cycleMs','nativePrivateWorkingBytes','allPrivateWorkingBytes','reactTimingEntries','allTimingEntries']};writeFileSync(join(folder,`round-${round}.json`),JSON.stringify(result));console.log(`COLLECTION_RESOURCE_ROUND=${JSON.stringify(result)}`);
  }catch(error){
    writeFileSync(join(folder,`round-${round}-failed.json`),JSON.stringify({round,pid,snapshots,cycles}));
    if(h.socket.readyState===1)console.log('COLLECTION_LOAD_DIAGNOSTIC='+JSON.stringify({network:{sockets:net.sockets.size,requests:net.requests,frames:net.frames},state:await evaluate(`window.__collectionLoad?{owner:window.__collectionLoad.owner,notice:window.__collectionLoad.notice}:null`).catch(()=>null)}));
    throw error;
  }finally{
    if(exitWatch){writeFileSync(exitSignal,'exit');await exitWatch.catch(()=>undefined);}
    if(instrumented&&h.socket.readyState===1)await evaluate(`(async()=>{const state=window.__collectionLoad;if(!state)return;const {commands}=await import('/src/lib/ipc/bindings.ts');commands.subscribeApiCollectionRequests=state.original;commands.acknowledgeApiCollectionRequests=state.acknowledge;for(const item of state.channels)if(item.channel.onmessage===item.wrapped)item.channel.onmessage=item.original;delete window.__collectionLoad;})()`).catch(()=>undefined);
    await net.close();
  }
}
