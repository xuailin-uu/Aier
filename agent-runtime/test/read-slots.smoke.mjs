import test from "node:test";
import assert from "node:assert/strict";
import { toolSlots } from "../dist/test-modules/context-reader.js";
import { runtimeDefaults } from "../dist/test-modules/protocol.js";

for (const width of [1,2,4,8,16,32]) test("100 reads with ordered barriers, width " + width, async () => {
  const reserve=toolSlots({...runtimeDefaults,MAX_PARALLEL_READS:width});
  const stalled=Promise.withResolvers();
  const events=[];
  let active=0, peak=0, version=1;
  const tasks=Array.from({length:102},async(_,index)=>{
    const write=index===100;
    const token=reserve(write?"exclusive":"read");
    await token.previous;
    events.push(index);
    peak=Math.max(peak,++active);
    try {
      if(index===0) await stalled.promise;
      else await Promise.resolve(); // Other admitted reads overlap for one microtask.
      if(write){assert.equal(active,1);version++;}
      else assert.equal(version,index===101?2:1);
    }finally{active--;token.release();token.release();}
  });
  await new Promise(resolve=>setImmediate(resolve));
  assert.equal(events.length,width===1?1:100);
  stalled.resolve();
  await Promise.all(tasks);
  assert.equal(peak,width);
  assert.equal(active,0);
  assert.deepEqual(events,Array.from({length:102},(_,n)=>n));
});

import {config,provider,runSidecar,sse} from "./fixture.mjs";
import {RunControl,runtimeParameters} from "../dist/test-modules/protocol.js";

test("named file widths are validated, shared by the broker, and unauthorised widths fail", async () => {
  assert.equal(runtimeParameters.parse({}).MAX_PARALLEL_READS, 8);
  for (const width of [0,33,-1,2.5]) {
    assert.equal(runtimeParameters.safeParse({MAX_PARALLEL_READS:width}).success,false);
  }
  for (const width of [1,2,4,8,16,32]) {
    const sent=[];
    const control=new RunControl(async frame=>{sent.push(frame);});
    control.configureReads(runtimeParameters.parse({MAX_PARALLEL_READS:width}));
    const pending=Array.from({length:width},(_,i)=>control.callSandbox("read_file",String(i),{operation:"run"}));
    await assert.rejects(control.callSandbox("grep","excess",{}), /ai.agent_protocol_error/);
    assert.equal(sent.length,width);
    for(const event of sent.reverse()) control.receive({sandboxResult:{id:event.id,output:event.callId,isError:false}});
    const answers=await Promise.all(pending);
    assert.deepEqual(answers.map(reply=>reply.output),Array.from({length:width},(_,i)=>String(i)));
  }
});

test("wider local reads do not raise network or evidence concurrency",async()=>{
  const reserve=toolSlots({...runtimeDefaults,MAX_PARALLEL_READS:32});
  const tokens=Array.from({length:4},()=>reserve("read",true));
  let admitted=0;
  const completions=tokens.map(async token=>{await token.previous;admitted++;});
  await new Promise(resolve=>setImmediate(resolve));
  assert.equal(admitted,2);
  for (const token of tokens) {await token.previous;token.release();}
  await Promise.all(completions);
  assert.equal(admitted,4);
});

for (const configured of [undefined, 4, 8, 16, 32]) test("SDK dispatches mixed read_file and grep at width " + (configured ?? "default"), async t => {
  const width = configured ?? 8;
  const parameters = configured === undefined ? {} : { runtimeParameters: { MAX_PARALLEL_READS: configured } };
  const calls=Array.from({length:32},(_,i)=>({
    id:"c"+i,name:i%2?"grep":"read_file",
    args:i%2?{pattern:"a+b",path:"/work/test"+i+".txt"}:{file_path:"/work/test"+i+".txt",offset:1,limit:1},
  }));
  const server=await provider((_,n)=>sse("chatCompletions",n===1?{calls}:{text:"ok"}));
  t.after(()=>server.close());
  let peak=0,count=0;
  const held=[];
  const {frames,stderrBytes}=await runSidecar(config(server.url, { contextLimit: 128000, ...parameters }),{
    frame(event,{write}){
      if(event.type!=="sandboxRequest")return;
      const query=event.arguments.readQuery;
      const i=Number(event.callId.slice(1));
      assert.equal(query.path,"/work/test"+i+".txt");
      assert.equal(query.kind,i%2?"grep":"read");
      if(i%2) assert.equal(query.pattern,"a+b");
      else {assert.equal(query.offset,1);assert.equal(query.limit,1);}
      held.push(event);
      count++;
      peak=Math.max(peak,held.length);
      if(held.length===width){
        for(const e of held.splice(0).reverse()){
          const q=e.arguments.readQuery;
          const output=q.kind==="grep"?q.path+":2:a+b "+e.callId+"\n":"     2\tline "+e.callId+"\n__DEEPAGENTS_READ_METADATA__\t3\n";
          write({sandboxResult:{id:e.id,output:JSON.stringify({output,exitCode:0,truncated:false}),isError:false}});
        }
      }
    }
  });
  assert.equal(frames.at(-1)?.type,"done",JSON.stringify(frames.at(-1)));
  assert.equal(count,32);
  assert.equal(peak,width);
  const done=frames.filter(frame=>frame.type==="tool"&&frame.call.status==="completed");
  assert.equal(done.length,32);
  for(const item of done)assert.ok(item.call.output.includes(item.call.id));
  assert.equal(stderrBytes,0);
});
