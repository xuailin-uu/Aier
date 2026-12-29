import { readFile, writeFile, access } from "node:fs/promises";
import { join, resolve, sep } from "node:path";
import assert from "node:assert/strict";
import { billingTable, desktopTables, dialogueTable } from "./report-evidence.mjs";

const root = resolve(process.argv[2]);
const read = name => readFile(join(root,name),"utf8");
const json = async name => JSON.parse((await read(name)).replace(/^\uFEFF/u, ""));
const source = async name => readFile(new URL(name, import.meta.url),"utf8");
const review = await json("review.json");
const history = (await read("phases.jsonl")).trim().split(/\r?\n/u).map(line=>JSON.parse(line));
const phases = [...new Map(history.map(item=>[item.phase,item])).values()].sort((a,b)=>a.phase.localeCompare(b.phase));
const area = async name => (await readFile("docs/智能体团队群组-"+name+".md","utf8")).split(/\r?\n/);
const plan = (await area("实现计划表")).join("\n");
assert.equal(phases.length,14,"每个实施阶段都须留证");
for(const item of phases) {
  const text = plan.split("### " + item.phase + " ")[1]?.split("\n##")[0];
  assert(text,"未找到阶段 " + item.phase);
  const checks=[...text.matchAll(/^- \[([x ])\]/gm)];
  assert.equal(item.checks,checks.flatMap((row,i)=>row[1]==="x"?[i+1]:[]).join(""),"同步计划勾选 " + item.phase);
  item.total=checks.length;
}
const matrix = (await area("验收标准")).filter(line=>/^\|A\d\d /u.test(line)).map(line=>{
  const [,title,setup,expect]=line.split("|");
  return {id:title.slice(0,3), title:title.slice(4), setup,expect};
});
assert.equal(matrix.length,27);
const cases = matrix.map(row=>({...row, ...review.cases[row.id]}));
assert.deepEqual(cases.map(row=>row.id),Array.from({length:27},(_,i)=>"A"+String(i+1).padStart(2,"0")));
for (const entry of cases) {
  assert(["通过","失败","未验证"].includes(entry.state), entry.id+" 缺少判定");
  assert(entry.result?.trim() && entry.proof?.length,entry.id+" 缺少证据");
  if(entry.state!=="通过") assert(entry.gap?.trim(),entry.id+" 缺少后续说明");
}
const files = new Set();
function proof(path) {
  assert(resolve(root,path).startsWith(root+sep),"Evidence must be local");
  files.add(path);
  return path;
}
for(const path of review.sources)proof(path);
for(const image of review.native)proof(image.path);
for (const item of [...history,...cases,...review.checks,...review.issues,...review.notes,...review.measures]) {
  for(const path of item.proof??[])proof(path);
}
if (review.tables) {
  const attachments = await json(proof(review.tables.attachments));
  const host = await read(proof(review.tables.host));
  const assign = (id,table) => {
    assert(table.values.every(row=>row.length===table.columns.length),id);
    cases.find(item=>item.id===id).table=table;
  };
  if (review.tables.desktop) desktopTables(await json(proof(review.tables.desktop)), assign);
  if (review.tables.dialogue) dialogueTable(await read(proof(review.tables.dialogue)), assign);
  if (review.tables.billing) billingTable(await json(proof(review.tables.billing)), assign);
  assert.equal(attachments.rows.length,19);
  assign("A19", {
    title:"文件选择、重开与实际使用",
    columns:["原件","选择","校验通过","预览","解析与限制","模型请求"],
    values:attachments.rows.map(row=>[row.path,row.selected+" 轮",row.intact?row.copies+" 次":"失败",row.display,row.parsed,row.model]),
  });
  const old = JSON.parse(host.match(/TEAM_LEGACY_MAP (\[.*\])/u)[1]);
  const short = key => key ? "…"+key.slice(-6) : "—";
  assert.equal(old.length,7);
  assign("A25", {
    title:"旧数据逐条核对",
    columns:["旧记录","新消息","回复","任务","原状态","当前状态","已读人数"],
    values:old.map(row=>[short(row.old), short(row.source), short(row.reply), short(row.task),row.status,row.state,row.receipts]),
  });
  const fields = [...host.matchAll(/A04 (unset|explicit|reset) (route|work) (\{.*\})/gu)];
  assert.equal(fields.length,6);
  assign("A04",{
    title:"隔离请求参数",
    columns:["配置","发起者","模型","temperature","presence_penalty","max_tokens","自定义开关","自定义层级"],
    values:fields.map(([,phase,sender,data])=>{
      const v=JSON.parse(data);
      return [{unset:"留空",explicit:"显式指定",reset:"重开恢复默认"}[phase],sender==="route"?"主控":"成员",
        v.model,v.temperature,v.presence_penalty,v.max_tokens,v.team_fixture?.enabled,v.team_fixture?.level].map(value=>String(value??"省略"));
    }),
  });
}
const measures = [];
for (const item of review.measures) {
  const before = await json(proof(item.before));
  const after = item.after && await json(proof(item.after));
  const compare = key => Array.from(new Set([...Object.keys(before[key]), ...Object.keys(after?.[key]??{})]),name=>({
    name,before:before[key][name],after:after?.[key]?.[name],
  }));
  measures.push({ ...item, latency:compare("latency"), resources:compare("resource"),
    machine: before.inputs, processes: [before.uniqueProcessIdentities,after?.uniqueProcessIdentities],
    failures:after?.failures,stopped:after?.stopped });
}
let throughput;
if (review.throughput) {
  const [before,after] = await Promise.all([review.throughput.before,review.throughput.after].map(file=>json(proof(file))));
  assert.deepEqual(after.plannedDelayMs,before.plannedDelayMs);
  for(const batch of [before,after]) {
    assert.equal(batch.rounds,3);
    assert.equal(batch.completed,batch.submitted);
    assert.equal(batch.completed,2*batch.rounds);
    assert.equal(batch.stopped,batch.rounds);
    assert.equal(batch.replayCalls,0);
    assert.equal(batch.errors.length,0);
    assert(batch.slots.every(slot=>slot.exit.code===0 && Array.isArray(slot.cleanup)));
    if (batch === after) assert(batch.slots.every(slot=>slot.cleanup.length===0));
  }
  const values = Object.entries(after.measurements).map(([name,current])=>{
    const prior = before.measurements[name];
    assert.equal(current.raw.length,prior.raw.length);
    return {name,before:prior,after:current};
  });
  throughput = { ...review.throughput, baselineCleanup:before.slots.flatMap(slot=>slot.cleanup).length, completed:after.completed, stopped:after.stopped, values };
}
const screens = [];
for (const [id,title] of Object.entries({
  "05-tasks":"任务与消息","02-room-m5":"群聊主区","03-context-m5":"右键菜单","04-mention":"提及成员",
  "06-tasks-1050x900":"两级任务栏","06-tasks-1050x585":"短窗口","07-tasks-dark":"深色主题",
  "08-group-info":"群信息","09-room-beta":"切换群组","10-attachment":"附件","11-return":"返回项目",
  "12-members":"团队管理","13-member-editor":"成员资料","01-ordinary":"普通对话",
})) {
  const baseline = "harness/before-v1/";
  screens.push({ id,title, urls:[proof(baseline+"prototype-"+id+".png"),proof(baseline+"app-"+id+".png"),proof(review.captures+"/app-"+id+".png")] });
}
for(const name of files)await access(join(root,name));
const payload = { ...review,history,phases,cases,screens,measures,throughput,files:files.size };
const data = JSON.stringify(payload).replaceAll("<","\\u003c");
const template = await source("report.html");
const script = await source("report-view.js");
const tokens = await readFile("src/styles/tokens.css","utf8");
const brand = "data:image/png;base64," + (await readFile("src-tauri/icons/64x64.png")).toString("base64");
const html = template.replace("/*BRAND*/",()=>brand).replace("/*THEME*/",()=>tokens).replace("/*REPORT*/",()=> "const report="+data+";\n"+script);
await writeFile(join(root,"群组协作验收报告.html"),html);
await writeFile(join(root,"report-files.json"),JSON.stringify(["群组协作验收报告.html",...Array.from(files).sort()],null,2));
console.log(JSON.stringify({file:"群组协作验收报告.html",phases:phases.length,cases:cases.length,screens:screens.length,proof:files.size,bytes:Buffer.byteLength(html)}));
