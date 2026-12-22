import test from 'node:test';
import assert from 'node:assert/strict';
import { googleBody, googleStream } from '../dist/test-modules/antigravity.js';

const input = {model:'demo', messages:[{role:'user', content:'hello'}]};
const sse = candidate => new Response(`data: ${JSON.stringify({response:{candidates:[candidate]}})}\n\n`, {headers:{'content-type':'text/event-stream'}});

test('Antigravity serializes the resolved project without adding output limits', () => {
  const payload = googleBody({...input, temperature:0}, 'resolved', new Map());
  assert.equal(payload.project, 'resolved');
  assert.equal(payload.model, 'demo');
  assert.equal(payload.userAgent, 'antigravity');
  assert.deepEqual(payload.request.generationConfig, {temperature:0});
  assert.throws(() => googleBody(input, '', new Map()));
  assert.equal(googleBody(input, null, new Map()).userAgent, undefined);
});

test('Antigravity converts completed text but rejects interrupted SSE', async () => {
  const content = {parts:[{text:'reply'}]};
  const stream = candidate => googleStream(sse(candidate), 'demo', new Map()).text();
  const reply = await stream({content,finishReason:'STOP'});
  assert.match(reply, /"content":"reply"/);
  assert.match(reply, /data: \[DONE\]/);
  await assert.rejects(stream({content}), /ai.agent_model_interrupted/);
});
