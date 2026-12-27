import {createServer,request} from 'node:http';
import {createServer as createTcpServer} from 'node:net';
import {createHash,randomUUID} from 'node:crypto';
import {once} from 'node:events';

const local='127.0.0.1';
function pass(value,message){if(!value)throw Error(message)}
async function listen(server) {
  server.listen(0,local);
  await once(server,'listening');
  const address=server.address();
  pass(address?.address===local,'Non-local service');
  return address.port;
}
function entryArgs(args) {
  pass(args.permit==='--private-desktop' && args.fresh && args.r.profile==='fresh','Only an isolated temporary application');
  const {call,until,r,nav}=args;
  const check=(tag,ok,data={})=>{r.checks.push({tag,...data,ok:!!ok});pass(ok,tag)};
  async function attach() {
    await nav('/api');
    await until(()=>call(()=>!!document.querySelector('.capture-navigation__actions')),12000,'API page');
    await call(async()=>{
      if(window.__resTestApi)return;
      const source=performance.getEntriesByType('resource').find(x=>x.name.includes('/assets/bindings-'))?.name;
      if(!window.__gateCommands && (!source||new URL(source).origin!==location.origin))throw Error('No application bindings');
      const app=window.__gateCommands??Object.values(await import(source)).find(o=>typeof o?.listApiCaptures==='function');
      if(!app)throw Error('Missing capture module');
      window.__resTestApi=app;
      window.__resTestCounts={subscribe:0,resume:0,disconnect:0,detach:0};
      for(const [name,counter] of Object.entries({subscribeApiCollectionRequests:'subscribe',resumeCollectionObserver:'resume',disconnectApiCollectionRequests:'disconnect',detachCollectionObserver:'detach'})){
        if(!app[name])continue;
        const original=app[name];
        app[name]=async(...params)=>{
          window.__resTestCounts[counter]++;
          const result=await original(...params);
          if(result.status==='ok'&&['subscribe','resume'].includes(counter))window.__resTestOwner=counter==='subscribe'?result.data:params[0];
          return result;
        };
      }
    });
  }
  async function invoke(name,...params){
    const result=await call((name,params)=>window.__resTestApi[name](...params),name,params);
    if(result.status==='error')throw Error(name+' '+result.error.code+' '+result.error.message);
    return result.data;
  }
  return {attach,check,invoke};
}
async function localFixture() {
  let stream,live,cancelled=false;
  const records=[],opened=[],unexpected=[],progress=[];
  let httpRuns=0,websocketRuns=0;
  const srv=createServer((req,res)=>{
    if(req.url==='/'&&req.headers['user-agent']?.includes('port-probe')){res.writeHead(204);res.end();return}
    if(req.method==='GET'&&/^\/capture\/[0-9]+$/.test(req.url)){
      records.push(Number(req.url.split('/').at(-1)));
      res.writeHead(200,{'Content-Type':'text/plain','Connection':'close'});
      res.end('fixture '+records.at(-1));return;
    }
    if(req.method==='GET'&&req.url==='/stream'){
      httpRuns++;
      stream=res;
      res.writeHead(200,{'Content-Type':'text/plain','Cache-Control':'no-store'});
      res.on('close',()=>{if(!res.writableEnded)cancelled=true});
      res.write('point-0\n');progress.push(0);return;
    }
    unexpected.push(req.method);res.writeHead(404);res.end();
  });
  srv.on('upgrade',(req,socket)=>{
    if(req.url!=='/ws'||req.headers.upgrade?.toLowerCase()!=='websocket'){unexpected.push('upgrade');socket.destroy();return}
    websocketRuns++;
    const key=createHash('sha1').update(req.headers['sec-websocket-key']+'258EAFA5-E914-47DA-95CA-C5AB0DC85B11').digest('base64');
    socket.write('HTTP/1.1 101 Switching Protocols\r\nUpgrade: websocket\r\nConnection: Upgrade\r\nSec-WebSocket-Accept: '+key+'\r\n\r\n');
    live=socket;socket.on('error',()=>{});
    socket.on('data',data=>{
      if((data[0]&15)===8) socket.end(Buffer.from([0x88,0]));
      if((data[0]&15)===9) socket.write(Buffer.from([0x8a,0]));
    });
    socket.on('close',()=>{if(live===socket)live=undefined});
  });
  srv.on('clientError',(_err,socket)=>socket.destroy());
  const port=await listen(srv);
  const proxy=await listenOnce();
  async function capture(n){
    const body=await new Promise((resolve,reject)=>{
      const query=request({hostname:local,port:proxy,method:'GET',agent:false,path:'http://'+local+':'+port+'/capture/'+n,
        headers:{Host:local+':'+port,Connection:'close'}},res=>{
        let s='';res.setEncoding('utf8');res.on('data',chunk=>s+=chunk);res.on('end',()=>resolve(s));res.on('error',reject)
      });
      query.once('error',reject);query.setTimeout(6500,()=>query.destroy(Error('Timed out waiting for local capture')));query.end()
    });
    pass(body==='fixture '+n,'Lost proxy response '+n);
  }
  function point(i) {
    pass(live && !live.destroyed,'WebSocket ended before point '+i);
    const text=Buffer.from('record-'+i);
    live.write(Buffer.concat([Buffer.from([0x81,text.length]),text]));
    opened.push(i);
    if(i>0 && stream&&!stream.writableEnded){
      pass(!cancelled,'Request interrupted');
      stream.write('point-'+i+'\n');progress.push(i);
    }
  }
  return {
    port,proxy,capture,point,records,opened,unexpected,progress,
    get connected(){return !!live&&!live.destroyed&&!!stream&&!cancelled},
    get wsActive(){return !!live&&!live.destroyed},
    get runs(){return {httpRuns,websocketRuns,cancelled}},
    complete:()=>stream?.end('done\n'),
    close:async()=>{live?.destroy();stream?.destroy();srv.closeAllConnections();await new Promise(resolve=>srv.close(resolve))},
  };
}
async function listenOnce() {
  const server=createTcpServer();
  const port=await listen(server);
  await new Promise(resolve=>server.close(resolve));
  return port;
}
async function assertFreed(port) {
  const server=createTcpServer();
  try { server.listen(port,local);await once(server,'listening'); }
  finally {server.close()}
}
export async function startMixedApi(args) {
  const {check,attach,invoke}=entryArgs(args);
  const {r,nav,until,call,delay,state}=args;
  const localServer=await localFixture();
  const {port,proxy,capture,point}=localServer;
  let finished=false;
  try {
    await attach();
    const status=await invoke('startApiCapture',{ip:local,port:proxy,systemProxy:false});
    check('b4 bound isolated listener',status.running&&!status.systemProxy&&status.address===local+':'+proxy,{systemProxy:status.systemProxy});
    await capture(1);
    await until(async()=>(await invoke('listApiCaptures')).some(x=>x.url.endsWith('/capture/1')&&x.status===200),6000,'Capture saved');
    const create=async(parentId,kind,name)=>invoke('createApiCollectionNode',{id:randomUUID(),parentId,kind,name});
    const group=await create(null,'collection','B4-local');
    async function endpoint(kind,path) {
      const node=await create(group.id,kind,'B4-'+kind);
      const {configuration,http,method,websocket}=await invoke('getApiCollectionDefinition',node.id);
      const url=(kind==='http'?'http':'ws')+'://'+local+':'+port+path;
      if(http?.settings){http.settings.followDebug=false;http.settings.saveHistory=true}
      if(websocket)websocket.followDebug=false;
      await invoke('saveApiCollectionDefinition',{nodeId:node.id,expectedRevision:node.revision,name:node.name,url,configuration,http,method,websocket});
      const saved=await invoke('getApiCollectionDefinition',node.id);
      check('b4 '+kind+' stored',saved.node.id===node.id&&saved.url===url);
      return {nodeId:node.id,expectedRevision:saved.node.revision,configuration:saved.configuration,url};
    }
    const http=await endpoint('http','/stream'),ws=await endpoint('websocket','/ws');
    await call(()=>document.querySelector('[aria-label="展开集合"]')?.click());
    const ownerId=await until(()=>call(()=>window.__resTestOwner),7000,'Subscribed to collection');
    async function openNode(name) {
      await until(()=>call(name=>{
        const target=[...document.querySelectorAll('.capture-navigation__menus *')].find(x=>!x.children.length&&x.textContent.trim()===name&&x.getClientRects().length);
        if(!target)return false;
        const control=name==='B4-local'?target.closest('.ant-tree-treenode')?.querySelector('.ant-tree-switcher'):target;
        if(!control)return false;
        control.click();return true;
      },name),6000,'Collection tree '+name);
    }
    await openNode('B4-local');
    await openNode('B4-http');
    await until(()=>call(()=>!!document.querySelector('[role=tab][aria-label*="B4-http"]')||[...document.querySelectorAll('[role=tab]')].some(x=>x.innerText?.includes('B4-http'))),5000,'HTTP tab');
    await openNode('B4-websocket');
    await until(()=>call(()=>[...document.querySelectorAll('[role=tab]')].some(x=>x.innerText?.includes('B4-websocket'))),5000,'WS tab');
    const executionId=randomUUID(),sessionId=randomUUID();
    const saved=await invoke('getApiCollectionDefinition',http.nodeId);
    await invoke('startApiCollectionWebsocket',{...ws,ownerId,sessionId,followDebug:false});
    await until(()=>localServer.wsActive,6000,'WebSocket connection');
    await invoke('startApiCollectionRequest',{...http,ownerId,executionId,http:saved.http,method:'GET'});
    await until(()=>localServer.connected,7000,'HTTP stream');
    point(0);await delay(250);
    await state('b4-running');
    await nav('/overview');await delay(500);
    await capture(2);
    point(1);
    // Complete a finite HTTP request away from the page. The independent
    // WebSocket and capture listener stay live across the entire tray interval.
    localServer.complete();
    await state('b4-away');
    let verified=false;
    return {
      async verify(){
        await capture(3);point(2);await delay(220);
        check('b4 background stream delivered',localServer.wsActive && !localServer.runs.cancelled,localServer.runs);
        verified=true;
      },
      async finish(){
        pass(verified,'Background input missing');
        await attach();
        await until(()=>call(()=>[...document.querySelectorAll('[role=tab]')].some(x=>x.innerText?.includes('B4-websocket'))),12000,'WebSocket tab restored');
        await capture(4);point(3);
        const list=await until(async()=>{
          const items=await invoke('listApiCaptures');
          return items.filter(x=>x.status===200&&x.url.includes('/capture/')).length>=4&&items;
        },7000,'Four completed captures');
        const captures=list.filter(x=>x.url.includes('/capture/')).map(x=>Number(x.url.split('/').at(-1))).sort();
        check('b4 captured exactly once',captures.join()==='1,2,3,4'&&localServer.records.join()===captures.join(),{captures,server:localServer.records});
        const messages=await until(async()=>{
          const page=await invoke('listApiCollectionWsMessages',{ownerId,sessionId,beforeSequence:null,limit:20});
          return page.retained>=4&&page;
        },9000,'WebSocket events');
        const previews=messages.items.filter(x=>x.direction==='received').sort((a,b)=>a.sequence-b.sequence).map(x=>x.preview);
        check('b4 received all frames',previews.join()==='record-0,record-1,record-2,record-3'&&!messages.dropped,{previews,dropped:messages.dropped});
        const response=await invoke('getApiCollectionResponse',ownerId,executionId);
        const history=await invoke('listApiCollectionHistory',{collectionId:group.id,offset:0,limit:20});
        check('b4 finite response and history',response.execution.state==='completed'&&response.body==='point-0\npoint-1\ndone\n'&&history.items.length===1,{state:response.execution.state,history:history.items.length,bytes:response.body.length});
        check('b4 no replay',localServer.runs.httpRuns===1&&localServer.runs.websocketRuns===1&&localServer.unexpected.length===0,{...localServer.runs,unexpected:localServer.unexpected.length});
        await state('b4-reconnected');
        await invoke('disconnectApiCollectionWebsocket',ownerId,sessionId);
        await until(()=>!localServer.wsActive,6000,'Disconnected WS');
        await invoke('stopApiCapture');
        await assertFreed(proxy);
        check('b4 explicit stop releases listener',true);
        await delay(400);
        if(args.mode==='api' && r.label.includes('-ackguard')){
          await call(()=>{
            const app=window.__resTestApi;
            const ack=app.acknowledgeApiCapture;
            window.__droppedAck=0;
            app.acknowledgeApiCapture=async()=>{
              window.__droppedAck++;
              app.acknowledgeApiCapture=ack;
              return {status:'ok',data:null};
            };
          });
          const next=await invoke('startApiCapture',{ip:local,port:proxy,systemProxy:false});
          check('restarted on original isolated port',next.running&&!next.systemProxy&&next.address===local+':'+proxy);
          await until(()=>call(()=>window.__droppedAck===1),5000,'withheld one acknowledgement');
          await state('capture-ack-pending');
          await delay(11000);
          await state('capture-ack-expired');
          await assertFreed(proxy);
          await delay(300);
          const released=r.status.at(-1)?.line??'';
          check('unexpected consumer loss releases the proxy',released.startsWith('MEASURE status ')&&
            !/"capture-(channel|listener)"\s*:\s*[1-9]/.test(released),{dropped:1});
          const remaining=await invoke('listApiCaptures');
          check('no requests repeated on fallback',remaining.filter(x=>x.url.includes('/capture/')).length===4&&
            localServer.runs.httpRuns===1&&localServer.runs.websocketRuns===1,localServer.runs);
        }
        if(args.mode==='api' && !args.r.label.includes('baseline')){
          await call(()=>document.querySelector('.capture-navigation__actions [aria-label="历史记录"]')?.click());
          await until(()=>call(()=>{
            const row=[...document.querySelectorAll('.api-history-scroll button, .api-history-scroll [role=button]')].find(x=>x.innerText.includes('/stream'));
            if(!row)return false;row.click();return true;
          }),6000,'History tab');
          await delay(350);
          await nav('/overview'); await delay(350);await state('b4-history-away');await nav('/api');
          const tab=await until(()=>call(()=>[...document.querySelectorAll('.api-history-content,[aria-label="接口历史工作区"]')].some(x=>x.getClientRects().length)),9000,'History restored');
          check('b4 history restored',tab);
        }
        if (args.mode==='api' && args.r.label.includes('closeprobe')) {
          const beforeClose=await call(()=>({...window.__resTestCounts}));
          await call(()=>{
            const close=document.querySelector('[data-workspace-path="/api"]')?.closest('.workspace-tab')?.querySelector('.workspace-tab__close');
            if(!close)throw Error('No API workspace close');
            close.click();
          });
          await until(()=>call(()=>!document.querySelector('[data-workspace-path="/api"]')),8000,'Closed API workspace');
          await delay(550);
          const counts=await call(()=>({...window.__resTestCounts}));
          const delta=Object.fromEntries(Object.keys(counts).map(k=>[k,counts[k]-beforeClose[k]]));
          r.checks.push({tag:'b4-close-counts',...delta,exact:delta.disconnect===1});
          await state('b4-closed');
        }
        finished=true;await state('b4-finished');
      },
      async close(){await localServer.close();r.apiCleanup={finished,unexpected:localServer.unexpected.length,frames:localServer.opened.length,...localServer.runs};}
    };
  } catch(error){r.apiCleanup={finished,...localServer.runs};await localServer.close();throw error}
}
export async function apiScenario(args) {
  const {hide,mark,restore,delay,holdMs,send,r}=args;
  const session=await startMixedApi(args);
  try {
    await hide();await mark('apiOffscreen');await delay(holdMs);
    await session.verify();await mark('apiHeld');send('status');await delay(230);
    const webviews=r.rows.at(-1).raw.filter(p=>p[2]==='webview').length;
    const target=holdMs>=120000&&!['before','base3'].includes(r.variant);
    r.checks.push({tag:'b4-sleep',webviews,expectDestroyed:target});
    if(target)pass(!webviews,'Live WebView during tagged hold');
    await restore(true);
    await session.finish();
  } finally {await session.close()}
}
