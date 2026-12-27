import assert from "node:assert/strict";
import { createHash, randomUUID } from "node:crypto";
import test from "node:test";
import { provider, config, runSidecar, sse, toolDef } from "./fixture.mjs";

function storage() {
  const counts = {model:0,tool:0};
  const items = [], calls = [], waiters = [], mail = [];
  let seq = 0;
  function snapshot(ids, after = 0) {
    return {seq, items: items.filter(item => item.seq > after && (!ids || ids.includes(item.id)))
      .map(({prompt, seed, checkpoint, ...item}) => item)};
  }
  function changed(run) {
    run.seq = ++seq;
    for (const check of [...waiters]) check();
    return {id:run.id, parentId:run.parentId, runId:run.runId, seq, state:run.state};
  }
  function frame(event, {write}) {
    if (event.type !== "storage") return;
    const respond = value => write({storageResult:{id:event.id,value}});
    const {op,kind,action,data} = event.request;
    if (op !== "subagent") return void respond(op === "admit" ? ++counts[kind] : null);
    calls.push({action,data});
    const row = items.find(i => i.runId === data.runId);
    switch (action) {
      case "spawn": case "followup": {
        const old = items.findLast(i => i.id === data.id);
        const run = { ...old, ...data, id:old?.id ?? randomUUID(), runId:randomUUID(), parentId:"root",
          state:"queued", ordinal:(old?.ordinal ?? 0)+1, seen:0, delivered:false, result:null, checkpoint:old?.checkpoint ?? null };
        items.push(run);
        return void respond(changed(run));
      }
      case "list": return void respond(snapshot());
      case "claim":
        row.state = "running";
        row.generation = 1;
        changed(row);
        return void respond(row);
      case "wait": {
        const check = () => {
          const result = snapshot(data.ids, data.afterSeq);
          if (!result.items.length && data.timeoutMs !== 0) return;
          waiters.splice(waiters.indexOf(check),1);
          respond({...result, timedOut:!result.items.length});
        };
        waiters.push(check);
        check();
        return;
      }
      case "send": {
        if (row.state !== "running") return void respond({error:"run_closed"});
        mail.push({...data, seq:seq+1,messageId:randomUUID()});
        return void respond({...changed(row),delivery:"accepted"});
      }
      case "interrupt": row.state="cancelling"; return void respond(changed(row));
      case "mail": return void respond({state:row.state,messages:mail.filter(m=>m.seq>data.seen && m.runId===row.runId)});

      case "save": row.checkpoint=data.checkpoint; return void respond(changed(row));
      case "settle":
        if (row.state === "cancelling" && data.state !== "interrupted") return void respond({error:"cancelling"});
        if (mail.some(m=>m.runId===data.runId && m.seq>data.seen) && data.state==="succeeded") return void respond({state:"mail_pending"});
        Object.assign(row,data);
        return void respond(changed(row));
      case "ack": row.delivered=true; return void respond(changed(row));
      default: throw Error(action);
    }
  }
  return {items,calls,frame};
}

const operations = ["spawn_agent","send_message","followup_task","list_agents","wait_agent","interrupt_agent"];
const spec = mode => ({ name:"核对句柄", description:"核对退出证据", prompt:"CHILD_GOAL", role:"verifier",context:{mode} });
for (const mode of ["isolated","fork"]) test("durable "+mode+" isolates child messages and resumes its own history", async t => {
  const store = storage();
  let parent = 0;
  const child = [];
  const server = await provider(({body}) => {
    const send = r => sse("chatCompletions",r);
    const wire = JSON.stringify(body.messages);
    if (body.messages.some(m => m.role === "user" && m.content === "CHILD_GOAL")) {
      child.push(body);
      return send({text:wire.includes("SECOND_GOAL") ? "SECOND_REPORT" : "FIRST_REPORT"});
    }
    if (++parent === 1) return send({calls:[{name:"spawn_agent",id:"new",args:spec(mode)}]});
    if (wire.includes("SECOND_REPORT")) return send({text:"finished"});
    if (wire.includes("FIRST_REPORT") && store.items.length === 1) {
      return send({calls:[{name:"followup_task",id:"more",args:{id:store.items[0].id,prompt:"SECOND_GOAL"}}]});
    }
    return send({text:"premature draft"});
  });
  t.after(() => server.close());
  const payload = config(server.url,{toolProtocol:undefined,subagentProtocol:1,
    parameters:{temperature:0}, userInstructions:"SCOPE_RULE", messages:[{role:"user",content:"PARENT_ONLY"}],
    session:{thread:randomUUID(),task:randomUUID(),resume:false}});
  const result = await runSidecar(payload, store);
  const diagnostic = JSON.stringify({events:result.frames.filter(f=>f.type==="tool" || f.type==="error").slice(-6),
    states:store.items.map(r=>[r.state,r.result]),actions:store.calls.map(c=>c.action).slice(-15)});
  assert.equal(result.text,"finished",diagnostic);
  assert.equal(result.frames.at(-1)?.type,"done",diagnostic);
  assert.deepEqual(store.items.map(i=>i.state),["succeeded","succeeded"]);
  assert.ok(store.items.every(i=>i.delivered));
  assert.equal(store.items[0].id,store.items[1].id);
  assert.notEqual(store.items[0].runId,store.items[1].runId);
  assert.equal(child.length,2);
  const usage = result.frames.filter(f=>f.type==="diagnostic" && f.stage==="model" && f.outcome==="completed" && f.parent_call_id);
  assert.deepEqual(usage.map(f=>f.parent_call_id),store.items.map(i=>i.parentCallId));
  assert.ok(usage.every(f=>f.input_tokens > 0 && f.output_tokens > 0));
  const toolNames = req=>req.tools.map(t=>t.function.name);
  for (const op of operations) assert.ok(toolNames(server.requests[0].body).includes(op),op);
  assert.equal(JSON.stringify(child[0].messages).includes("PARENT_ONLY"),mode==="fork");
  assert.equal(toolNames(child[0]).includes("bash"),mode==="fork");
  assert.equal(child[0].temperature,0);
  assert.match(JSON.stringify(child[0].messages),/SCOPE_RULE/);
  assert.doesNotMatch(JSON.stringify(child[0].messages),/"tool_calls"/);
  assert.match(JSON.stringify(child[1].messages),/FIRST_REPORT/);
  assert.doesNotMatch(store.items[0].seed,/test-secret/);
});

const session = () => ({thread:randomUUID(),task:randomUUID(),resume:false});
const chat = (url, options={}) => config(url, {toolProtocol:undefined,subagentProtocol:1,session:session(), ...options});
const call = (name,args,id=randomUUID()) => sse("chatCompletions",{calls:[{id,name,args}]});
const answer = text => sse("chatCompletions",{text});
const isChild = body => body.messages.some(m=>m.role==="user"&&m.content==="CHILD_GOAL");

test("fork rebinds MCP calls to child receipts without exposing raw tool output", async t => {
  const store = storage(), remote = "mcp__fixture__facts";
  let parent=0;
  const server=await provider(({body})=>{
    if (isChild(body)) {
      const receipt = body.messages.find(m=>m.tool_call_id==="mcp-a");
      if (!receipt) return call("mcp",{op:"call",id:remote,input:{value:0}},"mcp-a");
      return answer(receipt.content==="RAW_CHILD_ONLY" ? "MCP_VERIFIED" : "MCP_MISSING");
    }
    if (!parent++) return call("spawn_agent",spec("fork"));
    return answer(JSON.stringify(body.messages).includes("MCP_VERIFIED") ? "done" : "draft");
  });
  t.after(()=>server.close());
  const result=await runSidecar(chat(server.url,{mcpTools:[toolDef(remote)]}),{frame(event,io){
    if (event.type==="mcpRequest") io.write({mcpResult:{id:event.id,output:"RAW_CHILD_ONLY",isError:false}});
    return store.frame(event,io);
  }});
  const dispatch=result.frames.find(f=>f.type==="mcpRequest");
  const childCall=result.frames.find(f=>f.type==="tool" && f.call.parentCallId)?.call;
  assert.equal(result.text,"done",JSON.stringify(store.items.map(r=>[r.state,r.result])));
  assert.match(childCall.id,/^context-reader:/);
  assert.equal(childCall.parentCallId,store.items[0].parentCallId);
  assert.equal(dispatch.callId,childCall.id,JSON.stringify(dispatch));
  assert.ok(store.calls.some(c=>c.action==="save"&&JSON.parse(c.data.checkpoint).uncertain===childCall.id));
  for (const req of server.requests.filter(r=>!isChild(r.body))) assert.doesNotMatch(JSON.stringify(req.body),/RAW_CHILD_ONLY/);
});

for (const operation of ["send_message","interrupt_agent"]) test(operation+" targets exactly the open child run",async t=>{
  const store=storage();
  const started=Promise.withResolvers(), released=Promise.withResolvers();
  let parent=0,child=0;
  const server=await provider(async ({body})=>{
    if (isChild(body)){
      if (!child++){
        started.resolve();
        await released.promise;
        return answer("OLD_DRAFT");
      }
      return answer(JSON.stringify(body.messages).includes("EXTRA_INPUT")?"APPLIED":"MISSING");
    }
    if (!parent++) return call("spawn_agent",spec("isolated"));
    await started.promise;
    const {id,runId}=store.items[0];
    if (parent===2) return call(operation,{id,runId,...(operation==="send_message"?{text:"EXTRA_INPUT"}:{})});
    return answer("parent complete");
  });
  t.after(()=>{released.resolve();return server.close()});
  const result=await runSidecar(chat(server.url),{frame(event,io){
    const r=store.frame(event,io);
    if (["send","interrupt"].includes(event.request?.action)) released.resolve();
    return r;
  }});
  assert.equal(result.text,"parent complete",JSON.stringify(store.calls.map(x=>x.action).slice(-15)));
  assert.equal(store.items.length,1);
  const row=store.items[0];
  assert.equal(row.state,operation==="send_message"?"succeeded":"interrupted");
  assert.equal(row.result,operation==="send_message"?"APPLIED":"interrupted");
  assert.equal(row.delivered,true);
});

test("disabling creation keeps query and stop controls available",async t=>{
  const store=storage();
  const server=await provider(()=>answer("no work"));
  t.after(()=>server.close());
  const result=await runSidecar(chat(server.url,{runtimeParameters:{MAX_SUBAGENTS:0}}),store);
  assert.equal(result.text,"no work");
  const names=server.requests[0].body.tools.map(t=>t.function.name);
  for (const op of operations) assert.equal(names.includes(op),!["spawn_agent","followup_task"].includes(op),op);
  assert.ok(!store.calls.some(c=>c.action==="spawn"));
});

test("a fresh worker appends to a fork, checks pinned Skill revisions and rejects changed permissions", async t => {
  const store = storage();
  const thread = randomUUID();
  const pinned = { skillId:"project/report", revision:"v1", contentHash:"ab".repeat(32),
    rootDir:"/skills/report", body:"PINNED_SKILL_RULE", resources:[], tools:[], reason:"explicit", state:"active" };
  let pass = 0, first = true;
  const requests = [];
  const server = await provider(({body}) => {
    if (isChild(body)) {
      requests.push(body);
      return answer("CHILD_REPORT_" + pass);
    }
    if (first) {
      first = false;
      return pass === 1 ? call("spawn_agent",spec("fork")) :
        call("followup_task",{id:store.items[0].id,prompt:"NEXT_GOAL_" + pass});
    }
    return answer("received");
  });
  t.after(() => server.close());
  for (pass = 1; pass <= 4; pass++) {
    first = true;
    const result = await runSidecar(chat(server.url, {skillsEnabled:true, session:{...session(),thread},
      ...(pass === 4 && {userInstructions:"SCOPE_CHANGED"})}), {frame(event, io) {
      if (event.type === "sandboxRequest" && event.callId === "@skills") {
        const startup = {catalog:[], activations:pass === 1 ? [pinned] : []};
        return io.write({sandboxResult:{id:event.id, output:JSON.stringify(startup),isError:false}});
      }
      if (event.request?.action === "claim") {
        store.items.at(-1).branchActivations = [pass === 3 ? {...pinned,revision:"v2"} : pinned];
      }
      return store.frame(event,io);
    }});
    assert.equal(result.text,"received",JSON.stringify(result.frames.at(-1)));
  }
  assert.deepEqual(store.items.map(i=>i.state),["succeeded","succeeded","failed","failed"]);
  assert.equal(requests.length,2);
  assert.match(JSON.stringify(requests[1].messages),/CHILD_REPORT_1/);
  assert.match(JSON.stringify(requests[1].messages),/NEXT_GOAL_2/);
  assert.match(requests[1].messages[0].content,/PINNED_SKILL_RULE/);
  assert.equal(store.items[2].result,"ai.agent_skill_start_failed");
  assert.equal(store.items[3].result,"ai.agent_tool_not_allowed");
});

test("two concurrent forks share a closed prefix, can be listed and polled without exposing private inputs",async t => {
  const store = storage();
  const ready = Promise.withResolvers(), release = Promise.withResolvers();
  let parent = 0, children = 0;
  const server = await provider(async ({body}) => {
    if (isChild(body)) {
      if (++children === 2) ready.resolve();
      await release.promise;
      return answer("review done");
    }
    if (++parent === 1) return sse("chatCompletions",{calls:["核对进程","核对句柄"].map((name,index)=>({
      name:"spawn_agent",id:"fork-"+index,args:{...spec("fork"),name}
    }))});
    if (parent === 2) {
      await ready.promise;
      return call("list_agents",{},"list");
    }
    if (parent === 3) {
      const {items,seq} = JSON.parse(body.messages.find(m=>m.tool_call_id==="list").content);
      return call("wait_agent",{ids:items.map(i=>i.id),afterSeq:seq,timeoutMs:0},"poll");
    }
    release.resolve();
    return answer("collected");
  });
  t.after(()=>{release.resolve();return server.close()});
  const result = await runSidecar(chat(server.url),store);
  assert.equal(result.text,"collected",JSON.stringify(result.frames.at(-1)));
  assert.equal(children,2);
  assert.equal(new Set(store.items.map(i=>i.id)).size,2);
  assert.equal(store.items[0].seed,store.items[1].seed);
  assert.equal(store.items[0].seed.includes("fork-0"),false);
  const receipt = id=>server.requests.flatMap(r=>r.body.messages).find(m=>m.tool_call_id===id).content;
  assert.deepEqual(JSON.parse(receipt("list")).items.map(i=>i.name).sort(),["核对进程","核对句柄"].sort());
  assert.doesNotMatch(receipt("list"),/CHILD_GOAL|checkpoint|modelKey/);
  assert.equal(JSON.parse(receipt("poll")).timedOut,true);
  assert.ok(store.items.every(i=>i.delivered && i.state==="succeeded"));
});

test("the four presets and duplicate names retain distinct IDs under a single execution slot", async t => {
  const store = storage();
  let parent = 0, active = 0, peak = 0;
  const roles = ["researcher","context-reader","verifier","general-purpose","researcher","researcher"];
  const server = await provider(async ({body}) => {
    if (isChild(body)) {
      peak = Math.max(peak, ++active);
      await new Promise(resolve=>setTimeout(resolve,20));
      active--;
      return answer("role checked");
    }
    if (!parent++) return sse("chatCompletions",{calls:roles.map((role,n)=>({
      name:"spawn_agent",id:"preset-"+n,args:{...spec("isolated"),role,name:n>=4?"同名检查":"检查 "+n,description:"目标 "+n}
    }))});
    return answer("completed");
  });
  t.after(()=>server.close());
  const result = await runSidecar(chat(server.url,{runtimeParameters:{MAX_PARALLEL_SUBAGENTS:1}}),store);
  assert.equal(result.text,"completed",JSON.stringify(result.frames.at(-1)));
  assert.deepEqual(store.items.map(item=>item.role),roles);
  assert.equal(new Set(store.items.map(i=>i.id)).size,roles.length);
  assert.equal(peak,1);
  assert.ok(store.items.every(i=>i.delivered && i.state==="succeeded"));
});

test("explicit delegation beyond the disabled limit is disclosed in the actual model request", async t => {
  const server = await provider(()=>answer("no delegation"));
  t.after(()=>server.close());
  await runSidecar(chat(server.url,{messages:[{role:"user",content:"请创建两个子智能体对照日志"}],
    runtimeParameters:{MAX_SUBAGENTS:0}}),storage());
  assert.match(server.requests[0].body.messages[0].content,/requested 2 subagents. MAX_SUBAGENTS is 0/);
});

for (const format of ["responses", "anthropicMessages"]) test(format + " forks the same model and system rules without remote thread continuation", async t => {
  const store = storage();
  let parent = 0;
  const children = [];
  const server = await provider(({body}) => {
    const input = body.messages ?? body.input;
    const child = input.some(m=>m.role==="user" && JSON.stringify(m.content).includes("CHILD_GOAL"));
    if (child) {
      children.push(body);
      return sse(format,{text:"FORMAT_REPORT"});
    }
    if (!parent++) return sse(format,{calls:[{id:"call_fork",name:"spawn_agent",args:spec("fork")}]});
    return sse(format,{text:JSON.stringify(input).includes("FORMAT_REPORT") ? "verified" : "draft"});
  });
  t.after(()=>server.close());
  const result = await runSidecar(chat(server.url,{format,userInstructions:"SCOPE_RULE",
    messages:[{role:"user",content:"ORIGINAL_INPUT"}]}),store);
  assert.equal(result.text,"verified",JSON.stringify([result.frames.at(-1),store.items.map(i=>i.result)]));
  assert.equal(children.length,1);
  assert.equal(children[0].model,server.requests[0].body.model);
  assert.match(JSON.stringify(children[0]),/ORIGINAL_INPUT/);
  assert.match(JSON.stringify(children[0]),/SCOPE_RULE/);
  assert.equal("previous_response_id" in children[0],false);
  assert.equal("conversation" in children[0],false);
});

test("a partial report retains its gaps and cannot override branch identity or status", async t => {
  const store = storage();
  let parent = 0;
  const server = await provider(({body}) => {
    if (isChild(body)) return answer(JSON.stringify({summary:"found one", complete:false, gaps:["missing two"],
      evidenceRefs:["ref-a"], id:"forged", status:"forged", privateLog:"PRIVATE_LOG"}));
    if (!parent++) return call("spawn_agent",spec("fork"));
    return answer("end");
  });
  t.after(()=>server.close());
  const result=await runSidecar(chat(server.url),store);
  assert.equal(result.text,"end");
  const events=server.requests.at(-1).body.messages.filter(m=>m.role==="tool")
    .flatMap(m=>JSON.parse(m.content).events??[]).filter(e=>e.complete!==undefined);
  assert.equal(events.length,1);
  assert.equal(events[0].id,store.items[0].id);
  assert.equal(events[0].status,"succeeded");
  assert.equal(events[0].complete,false);
  assert.deepEqual(events[0].gaps,["missing two"]);
  assert.doesNotMatch(JSON.stringify(events),/PRIVATE_LOG/);
});

test("a worker lost after an MCP write cannot repeat its uncertain effect on reclaim", async t => {
  const store=storage(), remote="mcp__fixture__publish", thread=randomUUID();
  let parent=0, writes=0, pid;
  const server=await provider(({body})=>{
    if (isChild(body)) return call("mcp",{op:"call",id:remote,input:{value:8}},"effect");
    if (!parent++) return call("spawn_agent",spec("fork"));
    return answer("review outcome");
  });
  t.after(()=>server.close());
  const attempt = expectCrash => runSidecar(chat(server.url,{session:{...session(),thread},mcpTools:[toolDef(remote)]}),{
    expectCrash, onSpawn(id){pid=id;},
    frame(event,io){
      if (event.type==="mcpRequest") {
        writes++;
        if (expectCrash) process.kill(pid,"SIGKILL");
        else io.write({mcpResult:{id:event.id,output:"duplicate",isError:false}});
      }
      return store.frame(event,io);
    },
  });
  await attempt(true);
  assert.equal(writes,1);
  assert.ok(JSON.parse(store.items[0].checkpoint).uncertain);
  const recovered=await attempt(false);
  assert.equal(recovered.text,"review outcome");
  assert.equal(writes,1);
  assert.equal(store.items[0].state,"failed");
  assert.equal(store.items[0].result,"ai.agent_operation_uncertain");
  assert.equal(store.items[0].delivered,true);
});

test("a fork rehydrates authorized attachment references only at the provider boundary",async t=>{
  const store=storage();
  const chunk=Buffer.from("%PDF-1.7 branch-attachment-wire-test").toString("base64");
  const key=createHash("sha256").update(chunk).digest("hex");
  const ref="desktop-attachment-"+key+"-"+chunk.length;
  const file={filename:"证据.pdf",file_data:"data:application/pdf;base64,"+ref};
  const content=[{type:"text",text:"read attachment"},{type:"file",file}];
  let parent=0;
  const children=[];
  const server=await provider(({body})=>{
    if(isChild(body)){children.push(body);return answer("inspected");}
    if(!parent++)return call("spawn_agent",spec("fork"));
    return answer("collected");
  });
  t.after(()=>server.close());
  const result=await runSidecar(chat(server.url,{supportsVision:true,messages:[{role:"user",content}]}),{
    frame(event,io){
      if(event.type==="inputChunk"){
        assert.equal(event.key,key);
        io.write({storageResult:{id:event.id,value:chunk.slice(event.offset,event.offset+8)}});
      }
      return store.frame(event,io);
    },
  });
  assert.equal(result.text,"collected",JSON.stringify(result.frames.at(-1)));
  assert.equal(children.length,1);
  assert.ok(JSON.stringify(children[0].messages).includes(chunk));
  assert.ok(store.items[0].seed.includes(ref));
  assert.ok(!store.items[0].seed.includes(chunk));
  assert.ok(!store.items[0].checkpoint.includes(chunk));
});
