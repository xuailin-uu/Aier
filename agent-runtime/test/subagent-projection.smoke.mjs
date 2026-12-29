import assert from "node:assert/strict";
import test from "node:test";
import { AIMessage, ToolMessage } from "@langchain/core/messages";
import { projectBranchReceipts } from "../dist/test-modules/subagents/projection.js";

const assignment = { name:"同名", role:"verifier", description:"核对证据", context:{mode:"fork"}, prompt:"核对第二条" };
const created = { id:"branch", runId:"one", parentId:"root", state:"queued", seq:1 };
const item = { ...created, name:assignment.name, description:assignment.description, role:assignment.role, context:assignment.context,
  ordinal:1, seq:5, state:"succeeded", status:"succeeded", complete:false, summary:"部分证据", gaps:["未确认退出"],
  artifactRefs:["artifact:1"], evidenceRefs:["ref:9"], future:{source:"v2"} };
const tool = (name, value, status = "success") => new ToolMessage({ name, tool_call_id:"recycled", status,
  content:typeof value==="string" ? value : JSON.stringify(value) });
const spawn = new AIMessage({content:"", tool_calls:[{name:"spawn_agent",id:"recycled",args:assignment}]});

test("only repeated visible assignment metadata leaves the model copy of a wait receipt", () => {
  const event = { ...item, parentCallId:"subagent:internal" };
  const wait = tool("wait_agent",{events:[event],seq:7,more:false,timedOut:false});
  const input = [spawn,tool("spawn_agent",created),wait];
  const output = projectBranchReceipts(input);
  const {description, role, context, ...expected} = item;
  assert.deepEqual(JSON.parse(output[2].content),{events:[expected],seq:7,more:false,timedOut:false});
  assert.equal(output[2].tool_call_id,wait.tool_call_id);
  assert.equal(JSON.parse(wait.content).events[0].parentCallId,"subagent:internal");
  assert.equal(JSON.parse(wait.content).events[0].description,assignment.description);
  assert.deepEqual(JSON.parse(projectBranchReceipts([wait])[0].content).events,[item]);
});

test("list pagination, changed descriptions, other runs and failures remain distinguishable", () => {
  const other = {...item,runId:"two",ordinal:2};
  const changed = {...item,description:"追加要求",context:{mode:"fork",future:true}};
  const failed = {...item,state:"failed",status:"failed",parentCallId:"subagent:failure",summary:"ai.request_rejected"};
  const list = tool("list_agents",{items:[changed,other,failed],seq:8,nextCursor:"page-2"});
  const output = projectBranchReceipts([spawn,tool("spawn_agent",created),list]);
  const {role,...retained}=changed;
  assert.deepEqual(JSON.parse(output[2].content),{items:[retained,other,failed],seq:8,nextCursor:"page-2"});
});

test("errors, archived previews and unrelated tools retain their exact content", () => {
  const receipt = {events:[{...item,parentCallId:"subagent:internal"}],seq:7};
  const input = [tool("wait_agent",receipt,"error"),tool("wait_agent","read_evidence ref"),tool("mcp",receipt),
    tool("wait_agent",{...receipt,error:"invalid_cursor"})];
  assert.deepEqual(projectBranchReceipts(input).map(m=>m.content),input.map(m=>m.content));
});

test("failed work exposes a safe continuation on the same branch only when available", () => {
  const failed = { ...item, state:"failed", status:"failed", summary:"ai.request_rejected", complete:false };
  const interrupted = { ...failed, state:"interrupted", status:"interrupted" };
  const wait = tool("wait_agent", {events:[failed, interrupted], seq:7});
  const shown = JSON.parse(projectBranchReceipts([wait], true)[0].content).events;
  assert.equal(shown[0].continuation.tool, "followup_task");
  assert.equal(shown[0].continuation.id, failed.id);
  assert.deepEqual(shown[1], interrupted);
  assert.deepEqual(JSON.parse(wait.content).events[0], failed);
  assert.equal(projectBranchReceipts([wait], false)[0].content, wait.content);
});
