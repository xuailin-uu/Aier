import assert from "node:assert/strict";
import { Socket } from "node:net";
import { join } from "node:path";

const { root, baseURL, dimension, steps, recordErrors } = JSON.parse(process.argv[2]);
const endpoint = new URL(baseURL);
assert.equal(endpoint.protocol, "http:");
assert.equal(endpoint.hostname, "127.0.0.1");
assert.ok(endpoint.port);

// Install before loading the SDK. OpenAI's Node transport uses HTTP sockets.
const connect = Socket.prototype.connect;
Socket.prototype.connect = function (...args) {
  const options = Array.isArray(args[0]) ? args[0][0] : args[0];
  if (options?.host !== endpoint.hostname || Number(options.port) !== Number(endpoint.port)) {
    process.stderr.write("Mem0 fixture attempted a connection outside its loopback endpoint\n");
    process.exit(1);
  }
  return connect.apply(this, args);
};

const { Memory } = await import("mem0ai/oss");
const apiKey = "agent-memory-fixture";
const memory = new Memory({
  llm: { provider: "openai", config: { baseURL, apiKey, model: "fixture-chat" } },
  embedder: { provider: "openai", config: { baseURL, apiKey, model: "fixture-embedding", embeddingDims: dimension } },
  vectorStore: {
    provider: "memory",
    config: { collectionName: "fixture", dimension, dbPath: join(root, "vectors.db") },
  },
  historyStore: { provider: "sqlite", config: { historyDbPath: join(root, "history.db") } },
});

const actions = {
  add: (text, scope, infer) => memory.add(text, { ...scope, infer }),
  list: (filters) => memory.getAll({ filters }),
  search: (query, filters) => memory.search(query, { filters, topK: 3, threshold: 0.1 }),
  update: (id, text) => memory.update(id, { text }),
  delete: (id) => memory.delete(id),
  history: (id) => memory.history(id),
};
const results = [];
for (const [action, ...args] of steps) {
  assert.ok(Object.hasOwn(actions, action));
  try {
    results.push(await actions[action](...args));
  } catch (error) {
    if (!recordErrors || !/^Memory with ID .+ not found$/u.test(error.message)) throw error;
    results.push({ error: "memory_not_found" });
  }
}
process.stdout.write(`MEMORY_RESULTS ${JSON.stringify(results)}\n`);
