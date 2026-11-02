// Local-only native WebSocket acceptance fixture; no npm dependency or report files.
import assert from 'node:assert/strict';
import {createServer} from 'node:http';
import {createHash} from 'node:crypto';
import {writeFileSync} from 'node:fs';
import {join} from 'node:path';
export async function websocketAcceptance(h, requestId, folder) {
  const {command,evaluate,wait,click,text,openRecord,configTab,choose,saveConfig,contextCreate,addConfigRow,enterSecret,nativeFileDialog,cdp,pass,delay}=h;
  const http=await command('getApiCollectionDefinition',[requestId]),root=http.ancestors[0];
  await openRecord(root.id);await addConfigRow('参数','ws-scope','祖先');await addConfigRow('请求头','X-Ws-Scope','parent');
  await configTab('授权');await choose('[aria-label="授权类型"]','Bearer Token');await click('.collection-authorization .collection-secret-value');await enterSecret('native-ws-private-fixture');await saveConfig();
  const parent=http.ancestors.at(-1);
  await openRecord(parent.id);let nodes=await command('listApiCollectionNodes',[{parentId:parent.id,offset:0,limit:50}]);let node=nodes.items.find(x=>x.kind==='websocket');if(node)await openRecord(node.id);else{await contextCreate(parent.name,'websocket','WebSocket验收');nodes=await command('listApiCollectionNodes',[{parentId:parent.id,offset:0,limit:50}]);node=nodes.items.find(x=>x.kind==='websocket');}assert.ok(node);
  assert.deepEqual(await evaluate(`[...document.querySelectorAll('[aria-label="WebSocket 请求配置"] [role=tab]')].map(e=>e.textContent.split(' ')[0])`),['消息','参数','请求头']);pass('WebSocket uses exactly three configuration tabs');
  const sockets=new Set(),wire=[],heads=[];
  const server=createServer();
  function frame(op,payload){payload=Buffer.from(payload);let head;if(payload.length<126)head=Buffer.from([0x80|op,payload.length]);else if(payload.length<=65535){head=Buffer.alloc(4);head[0]=0x80|op;head[1]=126;head.writeUInt16BE(payload.length,2);}else{head=Buffer.alloc(10);head[0]=0x80|op;head[1]=127;head.writeBigUInt64BE(BigInt(payload.length),2);}return Buffer.concat([head,payload]);}
  server.on('connection',s=>{sockets.add(s);s.on('error',()=>{});s.on('close',()=>sockets.delete(s));});
  server.on('upgrade',(req,socket,initial)=>{
    assert.ok(heads.length<64);heads.push({url:req.url,headers:req.headers});
    const accept=createHash('sha1').update(req.headers['sec-websocket-key']+'258EAFA5-E914-47DA-95CA-C5AB0DC85B11').digest('base64');
    socket.write(`HTTP/1.1 101 Switching Protocols\r\nUpgrade: websocket\r\nConnection: Upgrade\r\nSec-WebSocket-Accept: ${accept}\r\nX-Fixture: native-ws\r\n\r\n`);
    let pending=Buffer.from(initial);
    socket.on('data',chunk=>{pending=Buffer.concat([pending,chunk]);assert.ok(pending.length<=1048640);while(pending.length>=2){const op=pending[0]&15;assert.ok(pending[1]&128,'client frames are masked');let n=pending[1]&127,offset=2;if(n===126){if(pending.length<4)return;n=pending.readUInt16BE(2);offset=4;}else if(n===127){if(pending.length<10)return;n=Number(pending.readBigUInt64BE(2));offset=10;}assert.ok(n<=1048576);if(pending.length<offset+4+n)return;const key=pending.subarray(offset,offset+4),data=Buffer.from(pending.subarray(offset+4,offset+4+n));for(let i=0;i<n;i++)data[i]^=key[i%4];pending=pending.subarray(offset+4+n);if(op===8){socket.end(frame(8,data));return;}if(op===1||op===2){assert.ok(wire.length<128);wire.push({op,data});socket.write(frame(op,data));}}});
  });
  await new Promise(r=>server.listen(0,'127.0.0.1',r));
  const port=server.address().port;
  async function edit(value){await wait(`!!document.querySelector('.collection-ws-editor .cm-content')`);await evaluate(`document.querySelector('.collection-ws-editor .cm-content').focus()`);await cdp('Input.dispatchKeyEvent',{type:'keyDown',key:'a',code:'KeyA',windowsVirtualKeyCode:65,modifiers:2});await cdp('Input.dispatchKeyEvent',{type:'keyUp',key:'a',code:'KeyA',windowsVirtualKeyCode:65,modifiers:2});await cdp('Input.insertText',{text:value});await evaluate('new Promise(r=>requestAnimationFrame(r))');}
  async function connected(){await wait(`document.querySelector('.collection-ws-response strong')?.textContent==='已连接'`);}
  async function disconnected(){await wait(`document.querySelector('.collection-ws-response strong')?.textContent==='已断开'`);}
  try {
    await text('[aria-label="WebSocket URL"]',`ws://127.0.0.1:${port}/socket?local=中文`);await saveConfig();await click('[aria-label="连接 WebSocket"]');await connected();
    assert.equal(heads.length,1);assert.equal(heads[0].headers.authorization,'Bearer native-ws-private-fixture');assert.ok(heads[0].headers['x-ws-scope'].split(', ').every(x=>x==='parent'));assert.ok(heads[0].url.includes('ws-scope=%E7%A5%96%E5%85%88'));pass('the real handshake inherits query, headers and protected authorization');
    assert.ok(await evaluate(`document.querySelector('[aria-label="WebSocket URL"]').disabled&&document.querySelector('[aria-label="跟随调试"]').disabled`));await configTab('参数');assert.ok(await evaluate(`document.querySelector('.collection-ws-handshake-fields').disabled`));await configTab('消息');pass('active handshakes freeze URL, follow setting and parameter/header controls');
    const cases=[['text','中文 native-ws-private-fixture',Buffer.from('中文 native-ws-private-fixture'),1],['JSON','{"汉字":1}',Buffer.from('{"汉字":1}'),1],['XML','<a>中文</a>',Buffer.from('<a>中文</a>'),1],['Binary (Base64)','AAH/',Buffer.from([0,1,255]),2],['Binary (Hex)','00 01 FF',Buffer.from([0,1,255]),2]];
    for(const [label,source,expected,op]of cases){await choose('[aria-label="WebSocket 消息类型"]',label);await edit(source);const before=wire.length;await click('[aria-label="发送 WebSocket 消息"]');const deadline=Date.now()+10000;while(wire.length===before){assert.ok(Date.now()<deadline);await delay(30);}assert.equal(wire.at(-1).op,op);assert.deepEqual(wire.at(-1).data,expected);await wait(`document.querySelector('.collection-ws-response').textContent.includes('接收 ${wire.length}')`);pass(`${label} sends exact bytes in a masked real frame`);}
    await choose('[aria-label="WebSocket 消息类型"]','JSON');await edit('invalid-json');const before=wire.length;await click('[aria-label="发送 WebSocket 消息"]');await wait(`[...document.querySelectorAll('[data-sonner-toast]')].some(e=>e.textContent.includes('JSON 消息格式无效'))`);assert.equal(wire.length,before);await edit('{"汉字":1}');pass('malformed JSON is rejected before sending and preserves the draft');
    await choose('[aria-label="WebSocket 消息类型"]','Binary (File)');const path=join(folder,'message.bin');writeFileSync(path,Buffer.from([0,255,10,13,128]));await click('.collection-ws-file .button');await nativeFileDialog('select',path,'选择 WebSocket 二进制文件');await wait(`document.querySelector('.collection-ws-file').textContent.includes('message.bin')&&!document.querySelector('.collection-ws-file .button').disabled`);await click('[aria-label="发送 WebSocket 消息"]');const deadline=Date.now()+10000;while(wire.length<6){assert.ok(Date.now()<deadline);await delay(30);}assert.deepEqual(wire.at(-1).data,Buffer.from([0,255,10,13,128]));pass('the native Windows file picker sends the selected binary bytes');
    await wait(`document.querySelectorAll('.collection-ws-message-row').length>=2&&document.querySelector('.collection-ws-response').textContent.includes('接收 6')`);
    assert.ok(!await evaluate(`document.querySelector('.collection-ws-response').textContent.includes('native-ws-private-fixture')`));pass('message previews and selected content hide inherited credentials');
    await click('[aria-label="查看 WebSocket 握手"]');await wait(`document.querySelector('.collection-ws-handshake')?.textContent.includes('native-ws')`);await click('[aria-label="关闭 WebSocket 握手"]');pass('the handshake response is available in the shared dialog');
    const theme=await evaluate(`(async()=>(await import('/src/stores/ui-store.ts')).useUiStore.getState().theme)()`);
    try{for(const value of ['light','dark','system']){await evaluate(`(async()=>(await import('/src/stores/ui-store.ts')).useUiStore.getState().setTheme(${JSON.stringify(value)}))()`);await delay(160);const selector='.collection-ws-message-row[aria-selected=true]';const surface=await evaluate(`getComputedStyle(document.querySelector('${selector}')).backgroundColor`);await h.point(selector);await h.point(selector,'mousePressed');assert.equal(await evaluate(`getComputedStyle(document.querySelector('${selector}')).backgroundColor`),surface);await h.point(selector,'mouseReleased');assert.ok(await evaluate(`{const e=document.querySelector('.collection-ws-response'),a=e.getBoundingClientRect(),b=document.querySelector('[aria-label="连接 WebSocket"],[aria-label="断开 WebSocket"]').getBoundingClientRect();a.height>200&&b.right<=innerWidth&&document.querySelectorAll('.api-collections [data-slot=resizable-panel]').length===2;}`));const picture=await cdp('Page.captureScreenshot',{format:'png'});writeFileSync(join(folder,`ws-${value}.png`),Buffer.from(picture.data,'base64'));pass(`${value} WebSocket split, selected/hover/active states stay usable`);}}finally{await evaluate(`(async()=>(await import('/src/stores/ui-store.ts')).useUiStore.getState().setTheme(${JSON.stringify(theme)}))()`);}
    await saveConfig();const saved=await command('getApiCollectionDefinition',[node.id]);assert.equal(saved.websocket.message.format,'binaryFile');assert.equal(saved.websocket.message.text.text,cases[0][1]);assert.equal(saved.websocket.message.text.json,cases[1][1]);pass('all independent format drafts and the protected file capability save together');
    await click('[aria-label="断开 WebSocket"]');await disconnected();assert.ok(!await evaluate(`document.querySelector('[aria-label="WebSocket URL"]').disabled`));pass('disconnect finishes transport cleanup and unlocks handshake fields');
    const probe=createServer();await new Promise(r=>probe.listen(0,'127.0.0.1',r));const capturePort=probe.address().port;await new Promise(r=>probe.close(r));
    let capturing=false;
    try {
      await command('startApiCapture',[{ip:'127.0.0.1',port:capturePort,systemProxy:false}]);capturing=true;
      await wait(`!document.querySelector('[aria-label="跟随调试"]').disabled`);await click('[aria-label="跟随调试"]');await saveConfig();
      await click('[aria-label="连接 WebSocket"]');await connected();
      const records=await command('listApiCaptures',[]);assert.ok(records.some(x=>x.collectionSource?.nodeId===node.id&&x.status===101));
      assert.ok(!JSON.stringify(heads.at(-1)).includes(node.id));pass('follow debug captures the real upgrade with source association and no wire marker');
      await command('stopApiCapture',[]);capturing=false;await wait(`document.querySelector('.collection-ws-response strong')?.textContent==='连接失败'`);pass('stopping capture terminates the owned WebSocket transport');
      await click('[aria-label="跟随调试"]');await saveConfig();
    } finally {if(capturing)await command('stopApiCapture',[]);}
    await click('[aria-label="连接 WebSocket"]');await connected();await click(`.collection-tab[data-node-id="${node.id}"] .icon-button`);await wait(`!document.querySelector('.collection-tab[data-node-id="${node.id}"]')`);const end=Date.now()+5000;while(sockets.size){assert.ok(Date.now()<end,'closing the tab releases its real TCP socket');await delay(30);}pass('closing a live WebSocket tab waits for its real TCP connection to close');
    await openRecord(node.id);assert.ok(await evaluate(`document.querySelector('.collection-ws-file').textContent.includes('message.bin')`));pass('reopening the saved interface restores its file mode without auto-connecting');
    console.log(JSON.stringify({wsNode:node.id,rootId:root.id,port}));
  } finally {for(const socket of sockets)socket.destroy();await new Promise(r=>server.close(r));const deadline=Date.now()+3000;while(sockets.size&&Date.now()<deadline)await delay(20);assert.equal(sockets.size,0);}
  return node.id;
}
