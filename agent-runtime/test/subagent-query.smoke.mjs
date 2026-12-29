import assert from "node:assert/strict";
import test from "node:test";
import * as branches from "../dist/test-modules/subagents/coordinator.js";

const previous = {
  id: "a", parentId: "root", runId: "run1", seq: 5, ordinal: 1, name: "A", description: "A",
  context: { mode: "fork" }, role: "verifier", state: "succeeded", delivered: true, result: "first report",
};
const next = { ...previous, runId: "run2", ordinal: 2, seq: 6, state: "running", delivered: false, result: null };

function coordinator(items, onWait, pageBytes = 1024) {
  const storage = async ({ action, data }) => {
    const seq = Math.max(...items.map(item => item.seq));
    if (action === "list") return { seq, items };
    assert.equal(action, "wait");
    if (data.ids.includes("other")) return { error: "not_found" };
    if (data.afterSeq > seq) return { error: "invalid_cursor" };
    const changes = items.filter(item => data.ids.includes(item.id) && item.seq > data.afterSeq);
    if (changes.length || data.timeoutMs === 0) return { seq, items: changes, timedOut: !changes.length };
    if (!onWait) assert.fail("no active run can produce a new event");
    return onWait(data);
  };
  return new branches.BranchCoordinator({ abort: new AbortController(), storage }, null, null, 1, pageBytes);
}

const wait = (c, afterSeq, options) => c.invoke("wait_agent", { ids: ["a"], afterSeq, ...options }, "call");

test("waiting at the current cursor returns for a closed or paused target without redelivering", async () => {
  for (const state of ["succeeded", "interrupted", "failed", "paused"]) {
    const c = coordinator([{ ...previous, state }, { ...next, id: "b" }]);
    const answer = await wait(c, 5);
    assert.equal(answer.quiescent, true);
    assert.equal(answer.timedOut, false);
    assert.deepEqual(answer.events, []);
  }
});

test("an unseen result remains available after a list cursor and is delivered only once", async () => {
  const c = coordinator([{ ...previous, delivered: false }]);
  const { seq } = await c.invoke("list_agents", {}, "list");
  const idle = await wait(c, seq);
  assert.equal(idle.unread, true);
  assert.deepEqual(idle.events, []);
  assert.equal((await wait(c, 0)).events[0].summary, "first report");
  assert.equal((await wait(c, 0)).events[0].summary, undefined);
  assert.ok(!(await wait(c, seq)).unread);
});

test("new rounds and active siblings can still wake an unbounded wait", async () => {
  for (const id of ["a", "b"]) {
    const active = { ...next, id };
    const finish = { ...active, seq: 7, state: "succeeded", result: "second report" };
    const c = coordinator([previous, active], () => ({ seq: 7, items: [finish] }));
    const answer = await wait(c, 6, { ids: [...new Set(["a", id])] });
    assert.deepEqual(answer.events.map(e => e.summary), ["second report"]);
  }
});

test("subscription renewal checks whether the target has since become idle", async () => {
  const items = [next];
  const c = coordinator(items, () => {
    assert.equal(items[0].state, "running", "renewed after a closed snapshot");
    items[0] = { ...previous, seq: 6 };
    return { seq: 6, items: [], timedOut: true };
  });
  assert.equal((await wait(c, 6)).quiescent, true);
});

test("explicit deadlines and authorization still belong to storage", async () => {
  const c = coordinator([previous], () => new Promise(resolve =>
    setTimeout(() => resolve({ seq: 5, items: [], timedOut: true }), 10)));
  assert.equal((await wait(c, 5, { timeoutMs: 0 })).timedOut, true);
  assert.equal((await wait(c, 5, { timeoutMs: 5 })).timedOut, true);
  await assert.rejects(wait(c, 6), { code: "invalid_cursor" });
  await assert.rejects(wait(c, 5, { ids: ["other"] }), { code: "not_found" });
});

test("query evidence ignores rotating cursors and distinguishes new pages and first delivery", async () => {
  const c = coordinator([{ ...previous, delivered: false }, next], undefined, 1);
  const evidence = (name, value) => branches.branchQueryEvidence(name, JSON.stringify(value));
  const first = await c.invoke("list_agents", {}, "first");
  const again = await c.invoke("list_agents", {}, "again");
  assert.ok(again.nextCursor);
  const second = await c.invoke("list_agents", { cursor: again.nextCursor }, "page");
  const key = evidence("list_agents", first);
  assert.ok(key);
  assert.equal(key, evidence("list_agents", again));
  assert.notEqual(key, evidence("list_agents", second));
  assert.notEqual(evidence("wait_agent", await wait(c, 0)), evidence("wait_agent", await wait(c, 0)));
  const empty = evidence("wait_agent", { events: [], seq: 7, timedOut: true });
  assert.ok(empty);
  assert.equal(empty, evidence("wait_agent", { events: [], seq: 8, timedOut: true }));
});
