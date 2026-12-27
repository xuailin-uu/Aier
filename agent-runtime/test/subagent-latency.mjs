// Run against a locally built bundle. The fake journal isolates provider and sidecar
// work from host SQLite and WebView scheduling; it cannot measure desktop readiness.
import assert from "node:assert/strict";
import { randomUUID } from "node:crypto";
import { appendFileSync } from "node:fs";
import { config, provider, runSidecar, sse } from "./fixture.mjs";

const label = process.argv[2];
const server = await provider(() => sse("chatCompletions", {text:"ready"}));
try {
  const counts = {model:0,tool:0};
  const result = await runSidecar(config(server.url, {
    toolProtocol:undefined, ...(label==="after" && {subagentProtocol:1}),
    session:{thread:randomUUID(),task:randomUUID(),resume:false}
  }), {
    onSpawn(pid) {
      if (process.env.BRANCH_MONITOR) appendFileSync(process.env.BRANCH_MONITOR, label+" "+pid+"\n");
    },
    frame(event,{write}) {
      if (event.type!=="storage") return;
      const r=event.request;
      const value=r.op==="admit" ? ++counts[r.kind] : r.op==="subagent" && r.action==="list" ? {items:[],seq:0} : null;
      write({storageResult:{id:event.id,value}});
    },
  });
  assert.equal(result.frames.at(-1).type,"done");
  assert.equal(result.text,"ready");
  assert.equal(server.requests.length,1);
  const exposed=server.requests[0].body.tools.map(tool=>tool.function.name);
  assert.equal(exposed.includes("spawn_agent"),label==="after");
  const bytes=Buffer.byteLength(JSON.stringify(server.requests[0].body));
  console.log(JSON.stringify({label,pid:result.pid,...result.timings,requests:1,bytes,tools:exposed.length}));
} finally { await server.close() }
