import test from "node:test";
import assert from "node:assert/strict";
import {randomUUID} from "node:crypto";
import {config,provider,runSidecar,sse} from "./fixture.mjs";

test("two durable jobs do not block foreground reads or each other's delivery",async()=>{
  const search="a".repeat(64),download="b".repeat(64);
  const jobs=new Map(),wait=new Map(),events=[],counts={model:0,tool:0};
  let foreground=0;
  const server=await provider(({body})=>{
    const child=JSON.stringify(body.messages).includes("Review the host receipt");
    if(child){
      events.push("child");
      return sse("chatCompletions",{text:"child verified"});
    }
    const n=++foreground;
    events.push("main"+n);
    const start=(id,job)=>({name:"background_task",id,args:{action:"start",job}});
    const collect=handle=>({name:"background_task",id:"collect"+n,args:{action:"collect",handle}});
    if(n===1)return sse("chatCompletions",{calls:[
      start("one",{kind:"search",query:"local fixture"}),
      start("two",{kind:"download",url:"https://example.org/fixture"}),
      {name:"ls",id:"files",args:{path:"/work"}}]});
    if(n===2){wait.get(search)?.();return sse("chatCompletions",{calls:[collect(search)]});}
    if(n===3){events.push(JSON.stringify(body.messages).includes("child verified")?"used search":"missing search");
      wait.get(download)?.();return sse("chatCompletions",{calls:[collect(download)]});}
    return sse("chatCompletions",{text:"verified"});
  });
  try{
    const {frames,text}=await runSidecar(config(server.url,{contextLimit:128000,delegationWebSearch:true,
      session:{task:randomUUID(),thread:randomUUID(),resume:false}}),{
      frame(e,{write}){
        if(e.type==="sandboxRequest"){
          events.push("files");
          write({sandboxResult:{id:e.id,output:JSON.stringify({output:"",exitCode:0,truncated:false}),isError:false}});
        }
        if(e.type!=="storage")return;
        const r=e.request;
        const send=value=>write({storageResult:{id:e.id,value}});
        if(r.op==="admit")return send(++counts[r.kind]);
        if(r.op!=="background")return send(null);
        const key=r.action==="start"?(r.data.kind==="search"?search:download):r.handle;
        const job=jobs.get(key)??{spec:r.data,handle:key,state:"accepted",payload:null,report:null};
        jobs.set(key,job);
        events.push(r.action+" "+key[0]);
        if(r.action==="execute"){
          wait.set(key,()=>{events.push("released "+key[0]);job.state="received";job.payload={source:key[0]};send(job);});
          return;
        }
        if(r.action==="report"){job.state="completed";job.report=r.data;}
        if(r.action==="collect")job.state="consumed";
        send(job);
      }
    });
    const info=JSON.stringify([events,frames.slice(-3)]).slice(0,1000);
    assert.equal(frames.at(-1)?.type,"done",info);
    assert.equal(text,"verified",info);
    assert.equal(events.filter(e=>e==="child").length,2,info);
    for(const [earlier,later] of [["files","main2"],["main2","released a"],["used search","released b"],["report b","collect b"]])
      assert.ok(events.indexOf(earlier)>=0 && events.indexOf(earlier)<events.indexOf(later),info);
    assert.equal(counts.model,6,info);
    assert.equal(counts.tool,5);
  }finally{await server.close();}
});

test("background evidence merges a verified todo into the same checkpoint without an update turn",async t=>{
  const task=randomUUID(),key="c".repeat(64),content="find the evidence",seen=[];
  const job={handle:key,state:"accepted",spec:{kind:"evidence",source:task,call:"saved",offset:0,target:{kind:"until",literal:"ok"}}};
  const server=await provider((_,n)=>{
    const call=(name,args)=>sse("chatCompletions",{calls:[{id:"step"+n,name,args}]});
    if(n===1)return call("write_todos",{todos:[{content,status:"in_progress"}]});
    if(n===2)return call("background_task",{action:"start",job:job.spec,completeTodo:content});
    if(n===3)return call("background_task",{action:"collect",handle:key});
    return sse("chatCompletions",{text:"verified"});
  });
  t.after(()=>server.close());
  const counters={model:0,tool:0};
  let submitted;
  const {frames}=await runSidecar(config(server.url,{contextLimit:128000,session:{task,thread:randomUUID(),resume:false}}),{
    frame(e,{write}){
      if(e.type!=="storage")return;
      const r=e.request;
      let value=null;
      if(r.op==="admit")value=++counters[r.kind];
      if(r.op==="put" && r.todos)seen.push(r.todos);
      if(r.op==="background"){
        if(r.action==="execute"){submitted=r.data;job.state="received";job.payload={complete:true,reason:"matched"};job.candidate=0;}
        if(r.action==="report"){job.state="completed";job.report=r.data;}
        if(r.action==="collect")job.state="consumed";
        value=job;
      }
      write({storageResult:{id:e.id,value}});
    }
  });
  assert.equal(frames.at(-1).type,"done",JSON.stringify(frames.at(-1)));
  assert.deepEqual(submitted,{items:[content],content});
  assert.deepEqual(seen.at(-1),[{content,status:"completed"}]);
  assert.deepEqual(counters,{model:4,tool:3});
});

test("reopen received and terminal jobs without another network dispatch",async()=>{
  const {BackgroundTasks}=await import("../dist/test-modules/background.js");
  const keys=["a".repeat(64),"b".repeat(64)];
  const events=[];
  const control={abort:new AbortController(),async boundary(){},async storage(request){
    events.push(request.action);
    if(request.action==="restore")return keys;
    const state=request.handle===keys[0]&&request.action!=="report"?"received":"completed";
    return {handle:request.handle,state,spec:{kind:"search",query:"fixture"},payload:{},report:"ok"};
  }};
  const tasks=new BackgroundTasks(control,{runtimeParameters:{MAX_PARALLEL_SUBAGENTS:1}});
  tasks.review=async()=>{events.push("review");return "ok";};
  await tasks.restore();
  await new Promise(resolve=>setImmediate(resolve));
  assert.deepEqual(tasks.pending(),keys);
  await tasks.close();
  assert.equal(events.includes("execute"),false);
  assert.equal(events.filter(e=>e==="report").length,1);
});

test("reject network jobs and undeclared dependencies before dispatch", async () => {
  const {BackgroundTasks} = await import("../dist/test-modules/background.js");
  const control = { storage() { assert.fail("no dispatch"); } };
  const config = {runtimeParameters:{MAX_PARALLEL_SUBAGENTS:1}};
  const offline = new BackgroundTasks(control,config);
  const online = new BackgroundTasks(control,{...config,delegationWebSearch:true});
  const start = job => ({action:"start",job});
  const search = {kind:"search",query:"sample"};
  assert.equal(offline.valid(start(search)),false);
  assert.equal(online.valid(start(search)),true);
  assert.equal(online.valid(start({...search,dependsOn:["self"]})),false);
  assert.equal(offline.valid({action:"collect",handle:"unknown"}),false);
});

test("closing a queued job prevents dispatch and releases its delegate slot", async () => {
  const {BackgroundTasks} = await import("../dist/test-modules/background.js");
  const key = "a".repeat(64), actions = [], held = Promise.withResolvers();
  const tasks = new BackgroundTasks({
    abort:new AbortController(), async boundary(){}, async storage(r) {
      actions.push(r.action);
      if (r.action==="restore") return [key];
      return {handle:key,spec:{kind:"search",query:"sample"},state:"accepted"};
    }
  },{runtimeParameters:{MAX_PARALLEL_SUBAGENTS:1}});
  const blocker = tasks.delegate(()=>held.promise);
  await tasks.restore();
  const closing = tasks.close();
  held.resolve();
  await Promise.all([blocker,closing]);
  assert.deepEqual(actions,["restore","get"]);
  assert.equal(await tasks.delegate(()=>"slot released"),"slot released");
});

test("a failed review keeps its sibling receipt and duplicate restore is inert", async () => {
  const {BackgroundTasks} = await import("../dist/test-modules/background.js");
  const keys = ["a".repeat(64),"b".repeat(64)], terminals = [];
  const tasks = new BackgroundTasks({
    abort:new AbortController(), async boundary(){}, async storage(r) {
      if (r.action==="restore") return keys;
      if (r.action!=="get") terminals.push([r.handle,r.action]);
      return {handle:r.handle,spec:{kind:"search",query:"sample"},state:"received",payload:{}};
    }
  },{runtimeParameters:{MAX_PARALLEL_SUBAGENTS:2}});
  tasks.review = async job => {
    if(job.handle===keys[0]) throw new Error("interrupted");
    return "sibling result";
  };
  await tasks.restore();
  await tasks.restore();
  await new Promise(resolve=>setImmediate(resolve));
  await tasks.close();
  assert.deepEqual(terminals.sort(),[[keys[0],"fail"],[keys[1],"report"]]);
});
