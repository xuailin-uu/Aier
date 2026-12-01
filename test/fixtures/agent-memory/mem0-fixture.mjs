import assert from "node:assert/strict";
import { execFile } from "node:child_process";
import { once } from "node:events";
import { mkdtemp, rm } from "node:fs/promises";
import { createServer } from "node:http";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { fileURLToPath } from "node:url";
import { promisify } from "node:util";

const exec = promisify(execFile);
const worker = fileURLToPath(new URL("./mem0-worker.mjs", import.meta.url));
const characterDimension = 4096;
export const project = { userId: "fixture-user", agentId: "a/duplicate" };
export const otherProject = { ...project, agentId: "b/duplicate" };
export const personal = { ...project, agentId: "personal" };
export const filters = ({ userId, agentId }) => ({ user_id: userId, agent_id: agentId });
export const add = (text, scope = project, infer = false) => ["add", text, scope, infer];
export const list = (scope = project) => ["list", filters(scope)];
export const search = (query, scope = project) => ["search", query, filters(scope)];
export const texts = ({ results }) => results.map(({ memory }) => memory);
export const savedId = ({ results }) => {
  assert.equal(results.length, 1);
  assert.ok(results[0].id);
  return results[0].id;
};

// Fixed character n-grams exercise the real vector store without importing an answer map.
export function characterEmbedding(text) {
  const chars = Array.from(text.normalize("NFKC").toLowerCase().replace(/\s+/gu, ""));
  const vector = Array(characterDimension).fill(0);
  for (const width of [1, 2, 3]) {
    for (let index = 0; index <= chars.length - width; index += 1) {
      let hash = 2166136261;
      for (const ch of chars.slice(index, index + width)) {
        hash = Math.imul(hash ^ ch.codePointAt(0), 16777619);
      }
      vector[(hash >>> 0) % characterDimension] += width;
    }
  }
  return vector;
}

export async function openFixture(registerCleanup, scriptedFacts = [], options = {}) {
  const { dimension = characterDimension, embed = characterEmbedding, recordErrors = false } = options;
  const temp = tmpdir();
  if (process.platform === "win32") {
    assert.match(temp, /^D:\\DeveloperToolbox(?:\\|$)/i, "Load the Windows build environment before running this fixture");
  }
  const root = await mkdtemp(join(temp, "agent-memory-eval-"));
  const errors = [];
  let completions = 0;
  const server = createServer({ requestTimeout: 10_000, headersTimeout: 5_000 }, async (req, res) => {
    try {
      assert.equal(req.method, "POST");
      assert.equal(req.headers.authorization, "Bearer agent-memory-fixture");
      const chunks = [];
      let bytes = 0;
      for await (const buffer of req) {
        bytes += buffer.length;
        assert.ok(bytes <= 256 * 1024, "Fixture request exceeded 256 KiB");
        chunks.push(buffer);
      }
      const body = JSON.parse(Buffer.concat(chunks).toString("utf8"));
      res.setHeader("content-type", "application/json");
      if (req.url === "/v1/embeddings") {
        const inputs = Array.isArray(body.input) ? body.input : [body.input];
        const vectors = await Promise.allSettled(inputs.map(async (input) => embed(input)));
        const failures = vectors.filter(({ status }) => status === "rejected");
        assert.equal(failures.length, 0, failures.map(({ reason }) => reason.message).join(", "));
        res.end(JSON.stringify({
          object: "list",
          model: body.model,
          data: vectors.map(({ value }, index) => ({ object: "embedding", index, embedding: value })),
          usage: { prompt_tokens: 0, total_tokens: 0 },
        }));
      } else {
        assert.equal(req.url, "/v1/chat/completions");
        const fact = scriptedFacts[completions++];
        assert.ok(fact && body.messages.at(-1).content.includes(fact), "Unexpected extraction input");
        res.end(JSON.stringify({
          id: "fixture-completion",
          object: "chat.completion",
          choices: [{
            index: 0,
            finish_reason: "stop",
            message: { role: "assistant", content: JSON.stringify({ memory: [{ text: fact, attributed_to: "user" }] }) },
          }],
        }));
      }
    } catch (error) {
      errors.push(error.message);
      res.writeHead(400).end("Unexpected fixture request");
    }
  });
  registerCleanup(async () => {
    if (server.listening) {
      await new Promise((resolve) => {
        server.close(resolve);
        server.closeAllConnections();
      });
    }
    await rm(root, { recursive: true, force: true });
    assert.deepEqual(errors, []);
    assert.equal(completions, scriptedFacts.length);
  });
  server.listen(0, "127.0.0.1");
  await once(server, "listening");
  const baseURL = `http://127.0.0.1:${server.address().port}/v1`;
  const env = {
    SystemRoot: process.env.SystemRoot,
    WINDIR: process.env.WINDIR,
    TEMP: root,
    TMP: root,
    TMPDIR: root,
    MEM0_DIR: join(root, "identity"),
    MEM0_TELEMETRY: "false",
    NODE_DISABLE_COMPILE_CACHE: "1",
  };
  // Each phase exits before the next opens the same on-disk stores.
  return async (...steps) => {
    const input = JSON.stringify({ root, baseURL, dimension, steps, recordErrors });
    const { stdout } = await exec(process.execPath, [worker, input], {
      cwd: root, env, timeout: 20_000, windowsHide: true,
    });
    const result = stdout.split(/\r?\n/u).find((line) => line.startsWith("MEMORY_RESULTS "));
    assert.ok(result, stdout);
    return JSON.parse(result.slice("MEMORY_RESULTS ".length));
  };
}
