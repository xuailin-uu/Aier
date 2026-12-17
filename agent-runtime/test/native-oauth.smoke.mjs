import assert from "node:assert/strict";
import test from "node:test";
import { bundled, config, provider, runSidecar, sse } from "./fixture.mjs";

for (const [service,base,format,path] of [
  ["codex","https://api.openai.com/v1","responses","/v1/responses"],
  ["claude","https://api.anthropic.com/v1","anthropicMessages","/v1/messages"],
  ["antigravity","https://cloudcode-pa.googleapis.com/v1internal","chatCompletions","/v1internal:streamGenerateContent"],
  ["xai","https://cli-chat-proxy.grok.com/v1","chatCompletions","/v1/chat/completions"],
]) test(service+" resolves credentials immediately before the SDK request", async t=>{
  const server=await provider(()=>service==="antigravity"
    ? {data:"data: "+JSON.stringify({response:{candidates:[{content:{parts:[{text:"verified"}]},finishReason:"STOP"}]}})+"\n\n"}
    : sse(format,{text:"verified"}));
  t.after(()=>server.close());
  const shim=`const send=globalThis.fetch; globalThis.fetch=(url,init)=>new URL(url).hostname==="tiktoken.pages.dev"
    ? Response.json({}):send(${JSON.stringify(server.url)}+new URL(url).pathname,init);`;
  const command=[bundled[0],"--import","data:text/javascript,"+encodeURIComponent(shim),...bundled.slice(1)];
  const {frames,text}=await runSidecar(config(base,{format,parameters:{},apiKey:"reference",oauth:{service,project:"example"}}),{
    command,frame(event,{write}) {
      if(event.type==="oauthAccess"){
        assert.equal(event.key,"reference");
        write({storageResult:{id:event.id,value:"fixture-token"}});
      }
    },
  });
  assert.equal(server.requests.length,1,JSON.stringify(frames.filter(e=>e.type==="error")));
  const req=server.requests[0];
  assert.equal(req.path,"/fixture"+path);
  assert.equal(req.headers.authorization,"Bearer fixture-token");
  assert.equal(req.headers["x-api-key"],undefined);
  if (service === "xai") {
    assert.equal(req.headers["x-xai-token-auth"], "xai-grok-cli");
    assert.equal(req.headers["x-grok-model-override"], req.body.model);
  } else {
    assert.equal(req.headers["x-xai-token-auth"], undefined);
  }
  if(service==="codex")assert.equal(req.body.store,false);
  if(service==="antigravity")assert.equal(req.body.project,"example");
  assert.equal(text,"verified");
  assert(!JSON.stringify(frames).includes("fixture-token"));
});

test("OpenRouter rate limit then nested 400 preserves the cause without exposing upstream text",async t=>{
  const server=await provider((_,n)=>n===1?{status:429,data:"{}"}:{
    status:400,data:JSON.stringify({error:{code:400,message:"Provider returned error",metadata:{
      raw:JSON.stringify({error:{message:"Invalid schema for function secret-fixture"}})}}})});
  t.after(()=>server.close());
  const {frames}=await runSidecar(config(server.url,{model:"z-ai/glm-5.3:free",parameters:{}}));
  assert.deepEqual(server.requests[1].body,server.requests[0].body);
  assert.deepEqual(frames.filter(f=>f.stage==="model"&&f.outcome==="failed").map(f=>[f.http_status,f.error_code]),
    [[429,"ai.rate_limited"],[400,"ai.invalid_tool_schema"]]);
  assert(!JSON.stringify(frames).includes("secret-fixture"));
});

test("a nested OpenRouter rate limit can recover without changing model or parameters", async t => {
  const server = await provider((_, n) => n === 1 ? {
    status: 400,
    data: JSON.stringify({ error: { code: 400, metadata: {
      raw: JSON.stringify({error: {code: "rate_limit_exceeded"}}),
    } } }),
  } : sse("chatCompletions", {text: "recovered"}));
  t.after(() => server.close());
  const {text} = await runSidecar(config(server.url, {model: "z-ai/glm-5.3:free", parameters: {}}));
  assert.equal(server.requests.length, 2);
  assert.deepEqual(server.requests[1].body, server.requests[0].body);
  assert.equal(text, "recovered");
});
