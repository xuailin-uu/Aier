// Offline only. Supply a stable read-only SQLite snapshot, optionally followed by one task ID.
import assert from "node:assert/strict";
import { DatabaseSync } from "node:sqlite";
import { statSync, existsSync } from "node:fs";
import { DesktopCheckpointer } from "../dist/test-modules/checkpoints.js";

const [, , path, selected] = process.argv;
const before = statSync(path);
assert.ok(!existsSync(path + "-wal"), "Use a closed snapshot with WAL applied");
const db = new DatabaseSync(path, {readOnly:true});
db.exec("PRAGMA query_only=ON");
const total = () => ({count:0, original:0, encoded:0, deltas:0, verified:0});
const all = total(), target = total();
try {
  const ids = db.prepare("SELECT DISTINCT task_id FROM ai_agent_checkpoints").all();
  const rows = db.prepare("SELECT id,data FROM ai_agent_checkpoints WHERE task_id=? ORDER BY rowid");
  for (const {task_id} of ids) {
    let base;
    const saver = new DesktopCheckpointer(task_id, {storage: async ({id}) => {
      assert.equal(id, base.id);
      return base;
    }});
    // Replay the original serialized byte stream. Never parse conversation content or execute tools.
    saver.serde = { dumpsTyped: async pair => pair, loadsTyped: async (type, bytes) => [type, bytes] };
    for (const {id,data} of rows.iterate(task_id)) {
      const pair = await saver.decode(JSON.parse(data));
      assert.ok(pair[0] !== "desktop-delta-v1", "Use pre-change checkpoints for this comparison");
      const encoded = await saver.snapshot(pair,id);
      if (encoded.anchor) {
        saver.anchor = encoded.anchor;
        base = {id,data:encoded.data,writes:[],parent:null};
      }
      const [type, bytes] = await saver.unpack(encoded.data);
      assert.ok(type === pair[0] && bytes.equals(pair[1]), "Restored bytes differ");
      for(const stats of task_id === selected ? [all,target] : [all]) {
        stats.count++;
        stats.original += Buffer.byteLength(data);
        stats.encoded += Buffer.byteLength(JSON.stringify(encoded.data));
        stats.deltas += Number(encoded.data[0].endsWith("desktop-delta-v1"));
        stats.verified++;
      }
    }
  }
  const after = statSync(path);
  assert.ok(before.mtimeMs === after.mtimeMs && before.size === after.size && (!existsSync(path + "-wal") || statSync(path + "-wal").size === 0));
  console.log(JSON.stringify({tasks:ids.length,all,target}));
} finally {
  db.close();
}
