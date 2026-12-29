import assert from "node:assert/strict";
import { readFile } from "node:fs/promises";

const snapshot = JSON.parse(await readFile("test/fixtures/ai-team/legacy.json", "utf8"));
const log = await readFile(process.argv[2], "utf8");
const rows = JSON.parse(log.match(/TEAM_LEGACY_MAP (\[.*\])/u)?.[1] ?? "null");
assert.equal(rows?.length, snapshot.turns.length);
assert.equal(new Set(rows.map(row => row.old)).size, rows.length);
const reopen = [...log.matchAll(/legacy pass=(\d+) turns=(\d+) messages=(\d+) rollbackSha256=(\w+) bytes=(\d+)/gu)];
assert.equal(reopen.length,2);
assert.notEqual(reopen[0][1],reopen[1][1]);
assert.deepEqual(reopen[0].slice(2),reopen[1].slice(2));

const ids = new Set();
const detail = snapshot.turns.map(turn=>{
  const result = rows.find(row => row.old===turn.id);
  assert.equal(result.turn,turn.id);
  assert.equal(result.source,turn.id);
  assert.equal(result.mode,turn.mode);
  assert.equal(result.status,turn.status);
  assert.equal(result.receipts,0);
  assert.equal(result.state,turn.status==="waiting" ? "interrupted" : turn.status);
  assert.equal(result.quote,turn.quoteId ?? null);
  assert.deepEqual(result.runs,turn.jobs.flatMap(job=>job.runIds));
  const work = ["dispatch","selected"].includes(turn.mode) &&
    turn.jobs.some(job=>job.goal.trim() && job.acceptance.trim() && job.proof);
  assert.equal(result.task,work ? turn.id : null);
  assert.equal(Boolean(result.reply),Boolean(turn.summary));
  for (const id of [result.source,result.reply].filter(Boolean)) {
    assert(!ids.has(id));
    ids.add(id);
  }
  const reason = !work ? (turn.mode==="discuss" ? "讨论发言，无执行计划" : "澄清，没有执行步骤")
    : turn.mode==="selected" ? "定向任务，保留原成员范围"
    : turn.status==="waiting" ? "旧计划标记中断，不自行接单"
    : result.runs.length ? "保留原执行引用，不补造缺失证据"
    : "分工、验收和依据齐全";
  return {...result, reason};
});
const [, , turns, messages, digest, bytes] = reopen[0];
assert.equal(Number(messages),ids.size);
assert.equal(Number(turns),rows.length);
console.log("# 旧版本隔离回放对账\n");
console.log("读回 "+turns+" 轮、"+messages+" 条消息和 "+detail.filter(r=>r.task).length+" 项历史计划。未映射 0 项，补造回执 0 条。两次重开均保留 "+bytes+" 字节原件，SHA-256 为 "+digest+"。\n");
console.log("下表来自真实解码测试的返回行，与固定输入按旧 ID 逐项核对。原消息 ID 同时用作新来源 ID。空白代表旧记录中没有对应对象。测试副本未设置引用的字段保持为空。最后一行只保留执行 ID，所指执行记录不在样本库中。\n");
console.log("| 旧 ID | 新来源 ID | 新回复 ID | 任务 ID | 原状态 | 当前状态 | 原执行 ID | 归类依据 |");
console.log("|---|---|---|---|---|---|---|---|");
for(const r of detail)console.log("| "+[r.old,r.source,r.reply,r.task,r.status,r.state,r.runs.join("、"),r.reason].join(" | ")+" |");
