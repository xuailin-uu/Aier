// Same bundled runtime as the desktop, with deterministic loopback model and host substitutes.
import assert from "node:assert/strict";
import { randomUUID } from "node:crypto";
import { setTimeout as sleep } from "node:timers/promises";
import { config, provider, runSidecar, sse } from "./fixture.mjs";

export async function sample(kind, optimized) {
  const source = randomUUID(), counts = {model:0,tool:0};
  const raw = Array.from({length:8},(_,i)=>String(i).padEnd(2048,"x")).join("");
  const transcript = [], reads = [], requests = [];
  let live=0, peak=0, readIndex=0;
  const server = await provider(async ({body}, n) => {
    requests.push(body);
    await sleep(60);
    const call = (name,args,i=n)=>({name,args,id:"eff_"+i});
    let calls = [];
    if (kind==="pages" && n<=(optimized?1:8)) {
      calls=[call("read_evidence",{source,call:"log",offset:(n-1)*2048,...(optimized?{target:{kind:"end"}}:{})})];
    } else if (kind==="files" && n===1) {
      calls=Array.from({length:8},(_,i)=>call("ls",{path:"/work/d"+i},i));
    }
    return sse("chatCompletions",calls.length?{calls}:{text:"verified"});
  });
  try {
    const {frames, timings,text}=await runSidecar(config(server.url,{contextLimit:128000,runtimeParameters:{MAX_PARALLEL_READS:2},session:{task:source,thread:randomUUID(),resume:false}}),{
      frame(e,{write}){
        if(e.type==="diagnostic") transcript.push([e.stage,e.outcome,e.step,e.queue_ms,Math.round(performance.now())]);
        if(e.type==="storage"){
          const r=e.request; let value=null;
          if(r.op==="admit") value=++counts[r.kind];
          if(r.op==="readEvidence"){
            const end=r.target?raw.length:r.offset+r.limit;
            const text=raw.slice(r.offset,end); reads.push(text);
            value={text,offset:r.offset,next:end>=raw.length?null:end,source,call:"log"};
          }
          write({storageResult:{id:e.id,value}});
        }
        if(e.type==="sandboxRequest"){
          peak=Math.max(peak,++live);
          const idx=readIndex++;
          setTimeout(()=>{live--; write({sandboxResult:{id:e.id,output:JSON.stringify({output:"",exitCode:0,truncated:false}),isError:false}})},idx===0?300:40);
        }
      }
    });
    assert.equal(frames.at(-1)?.type,"done",JSON.stringify(frames.slice(-2)).slice(0,400));
    assert.equal(text,"verified");
    assert.equal(requests.length,counts.model);
    if(kind==="pages"){
      assert.equal(reads.join("")===raw,true);
      for(const page of reads)assert.ok(requests.some(r=>JSON.stringify(r.messages).includes(page)),"page absent from actual model input");
    }
    if(kind==="files") { assert.equal(readIndex,8); assert.equal(peak,2); }
    assert.equal(transcript.filter(a=>a[1]==="started"&&a[0]==="tool").length,counts.tool);
    const origin=transcript.find(a=>a[0]==="model"&&a[1]==="started")[4];
    for(const row of transcript)row[4]-=origin;
    return {kind,optimized,...counts,peak,ms:Math.round(timings.terminal-timings.model),total:Math.round(timings.terminal),transcript};
  } finally {await server.close()}
}
// Same hosted-search delay, local work and answer. Original: synchronous researcher.
// Updated: submit hosted work, read files while blocked, then wait on that handle.
async function overlap(optimized){
  const handle="b".repeat(64);
  const job={handle,spec:{kind:"search",query:"fixture"},state:"accepted"};
  const counts={model:0,tool:0},timeline={};
  let parent=0,child=0,start=0;
  const now=()=>Math.round(performance.now()-start);
  const server=await provider(async({body})=>{
    const names=body.tools?.map(t=>t.function?.name)??[];
    const isChild=names.includes("search_web")||JSON.stringify(body.messages).includes("Review the host receipt");
    const n=isChild?++child:++parent;
    await sleep(60);
    const call=(name,args)=>sse("chatCompletions",{calls:[{name,args,id:(isChild?"child":"parent")+n}]});
    if(isChild){
      if(!optimized&&n===1)return call("search_web",{query:"fixture"});
      assert.ok(JSON.stringify(body.messages).includes("remote-verified"));
      return sse("chatCompletions",{text:"research-verified"});
    }
    if(n===1)return optimized?call("background_task",{action:"start",job:job.spec})
      :call("task",{subagent_type:"researcher",description:"Find fixture."});
    if(n===2)return call("ls",{path:"/work"});
    if(n===3&&optimized)return call("background_task",{action:"collect",handle});
    assert.ok(JSON.stringify(body.messages).includes("research-verified"));
    return sse("chatCompletions",{text:"verified"});
  });
  try{
    const {frames,timings,text}=await runSidecar(config(server.url,{contextLimit:128000,delegationWebSearch:true,
      session:{task:randomUUID(),thread:randomUUID(),resume:false}}),{frame(e,{write}){
        if(!start&&e.type==="diagnostic"&&e.stage==="model")start=performance.now();
        const remote=callback=>{timeline.network=now();setTimeout(()=>{timeline.received=now();callback();},900);};
        if(e.type==="storage"){
          const r=e.request;
          const send=value=>write({storageResult:{id:e.id,value}});
          if(r.op==="admit")return send(++counts[r.kind]);
          if(r.op!=="background")return send(null);
          if(r.action==="execute")return remote(()=>{job.state="received";job.payload={title:"remote-verified"};send(job);});
          if(r.action==="report"){job.report=r.data;job.state="completed";}
          if(r.action==="collect")job.state="consumed";
          return send(job);
        }
        if(e.type==="sandboxRequest"){
          const reply=data=>write({sandboxResult:{id:e.id,output:JSON.stringify(data),isError:false}});
          if(e.name==="search_web")return remote(()=>reply([{title:"remote-verified"}]));
          timeline.local=now();
          setTimeout(()=>{timeline.finished=now();reply({output:"",exitCode:0,truncated:false});},500);
        }
    }});
    assert.equal(frames.at(-1)?.type,"done",JSON.stringify(frames.slice(-2)).slice(0,410));
    assert.equal(text,"verified");
    assert.equal(timeline.local<timeline.received,optimized,JSON.stringify(timeline));
    assert.ok(timeline.finished>timeline.local && timeline.received>timeline.network);
    assert.equal(parent+child,counts.model);
    return {kind:"overlap",optimized,...counts,child,parent,timeline,ms:Math.round(timings.terminal-timings.model),total:Math.round(timings.terminal)};
  }finally{await server.close();}
}
if(process.argv[1]?.endsWith("/efficiency.mjs")){
  for(const kind of process.argv[4]?[process.argv[4]]:["pages","files","overlap"])for(let i=0;i<Number(process.argv[3]??1);i++)
    console.log(JSON.stringify(kind==="overlap"?await overlap(process.argv[2]==="after"):await sample(kind, process.argv[2]==="after")));
}
