import assert from "node:assert/strict";

const short = id => id ? "…" + id.slice(-8) : "—";
const fixed = amount => Number(amount.toFixed(3));

export function desktopTables({ unread, receipts, joint, reports }, assign) {
  assert.equal(reports.length, 3);
  assert.equal(new Set(reports.map(row => row.index)).size, 1);
  for (const report of reports) {
    assert(Object.values(report.released).every(Boolean), report.name);
    assert(report.runs.every(row => !row.forced && row.exit.code === 0), report.name);
  }
  const [original, revised, independent] = joint.turns;
  assert.equal(joint.turns.length, 3);
  assert.equal(original.status, "superseded");
  assert.equal(revised.taskId, original.taskId);
  assert.equal(revised.previous, original.id);
  assert.equal(revised.quoted, joint.initial.id);
  assert(joint.initial.fileIds.includes(revised.quotedFile));
  assert.equal(independent.source, revised.source);
  assert.notEqual(independent.taskId, revised.taskId);
  assert.equal(revised.status, "done");
  assert.equal(independent.status, "done");
  assign("A08", {
    title:"同一条修改消息关联两项目标",
    columns:["操作","来源消息","任务","计划版本","本次执行","引用文件","结果"],
    values:joint.turns.map((row,i)=>[
      ["首次派发","引用改版","另建清单"][i], short(row.source), short(row.taskId), row.planVersion,
      short(row.id), short(row.quotedFile), row.status==="done" ? "完成" : "旧版已替代",
    ]),
  });
  assert.equal(unread.anchors.length, 3);
  assign("A10", {
    title:"Windows 分屏切群前后定位",
    columns:["位置","切换前消息","切换后消息","原偏移（px）","恢复偏移（px）","差值（px）"],
    values:unread.anchors.map(({before,after,delta,oneDevicePixel},i)=>{
      assert.equal(before.id,after.id);
      assert(Math.abs(delta)<=oneDevicePixel);
      return [["顶部","中段","跳至末条"][i],short(before.id),short(after.id),fixed(before.offset),fixed(after.offset),fixed(delta)];
    }),
  });
  assert.equal(new Set(receipts.targets).size,5);
  assert.equal(receipts.two.length,2);
  assert.equal(receipts.all.length,5);
  assert.equal(receipts.restart.length,5);
  assign("A14", {
    title:"群消息 " + short(receipts.id) + " 的已读凭证",
    columns:["成员","两人读入时","全部读入时","首次请求","首次读入（UTC）","重启复核"],
    values:receipts.targets.map(member=>{
      const match = list => list.find(receipt=>receipt.memberId===member);
      const first=match(receipts.two);
      const all=match(receipts.all);
      assert(all?.requestId && all.at);
      if(first)assert.deepEqual(first,all);
      assert.deepEqual(all,match(receipts.restart));
      return [short(member),first?"已读":"未读","已读",short(all.requestId),new Date(all.at).toISOString().slice(11,23),"同一回执"];
    }),
  });
  assert.equal(unread.new.length,3);
  assert.deepEqual(unread.holes,unread.new.slice(0,2));
  assert.deepEqual(unread.holes,unread.tray);
  assert.deepEqual(unread.holes,unread.restart);
  assert.equal(unread.cleared.length,0);
  assign("A15", {
    title:"跳至最后一条后仍然未读的消息",
    columns:["操作","未读数","第一条","第二条","第三条"],
    values:[
      ["后台收到新消息",unread.new],["仅查看末条",unread.holes],
      ["托盘恢复",unread.tray],["重启",unread.restart],["逐条进入视区",unread.cleared],
    ].map(([label,ids])=>[label,ids.length,...unread.new.map(id=>ids.includes(id)?short(id):"已读")]),
  });
  const {decision, retired, stale, handoff, praise} = joint;
  assert.equal(decision.id,retired.id);
  assert.equal(decision.values.length,2);
  assert(decision.values.every(item=>item.pinned));
  assert(retired.absent && stale.failed && stale.requestId);
  const memory = joint.evidence.filter(item=>item.stage === "next" || item.stage === "praise");
  assert.equal(memory.length,4);
  for(const phase of ["next","praise"]) {
    const pair = memory.filter(item=>item.stage === phase);
    assert.deepEqual(pair.map(item=>item.kind).sort(), ["joint-route","joint-speech"]);
    const current = phase === "next";
    assert(pair.every(item=>item.source === (current ? handoff.id : praise.id)));
    assert(pair.every(item=>item.seenOriginal && item.seenTitle && !item.foreignMarker));
    assert(pair.every(item=>item.seenOld === false && item.seenNew === current));
  }
  const [oldNote,newNote] = decision.values;
  assign("A22", {
    title:"更正并移除决定后，逐次检查同群请求",
    columns:["时点","来源消息","执行方","初版 · "+oldNote.text,"修订 · "+newNote.text,"原目标","其他群内容"],
    values:memory.map(item=>[
      item.stage === "next" ? "重启后接手" : "删除后致谢",
      short(item.source), item.member ? "成员 "+short(item.member) : "主控",
      item.seenOld ? "包含" : "未带入", item.seenNew ? "包含" : "未带入",
      item.seenOriginal ? "保留" : "缺失", item.foreignMarker ? "包含" : "未带入",
    ]),
  });
}

export function dialogueTable(host, assign) {
  const examples = Array.from(host.matchAll(/TEAM_SPEECH_CASE (\{.*\})/gu),match=>JSON.parse(match[1]));
  const obligations = [
    ["干得不错", 0, 1],
    ["干得不错，再把首页优化一下", 1, 1],
    ["各说一句你们的看法", 0, 2],
    ["大家怎么看？", 0, 1],
    ["请每个人各给一个意见", 0, 3],
    ["这项现在进度呢", 0, 1],
    ["详细解释取舍，再给出完整报告", 1, 1],
    ["配色你看着办，按上文继续制作", 1, 1],
    ["删掉那个项目，同时整理当前说明", 1, 2],
  ];
  const values = obligations.map(([text,tasks,replies])=>{
    const matched = examples.filter(row=>row.text.endsWith(text));
    assert.equal(matched.length, 1, text);
    const [row] = matched;
    assert.equal(row.tasks.length,tasks,text);
    assert.equal(row.replies.length,replies,text);
    assert.equal(row.tools,0,text);
    if(text === "干得不错")assert.equal(row.replies[0].body,"谢谢认可！");
    return [row.text, row.replies.map(r=>r.name+"　"+r.body).join("\n"), row.tasks.length, row.tools, short(row.source)];
  });
  assign("A06",{
    title:"本机受控回答与群聊中实际保存的消息",
    columns:["用户消息","公开答复","关联任务数","工具次数","来源消息"],
    values,
    multiline: [0,1],
  });
}

export function billingTable(turns, assign) {
  const requests = new Map();
  const occurrences = new Map();
  for (const turn of turns) for (const item of turn.usage) {
    occurrences.set(item.requestId,1+(occurrences.get(item.requestId)??0));
    if(item.status==="streaming") continue;
    const row = { ...item, taskId:turn.taskId };
    if(requests.has(item.requestId)) assert.deepEqual(requests.get(item.requestId),row);
    requests.set(item.requestId,row);
  }
  const rows = [...requests.values()];
  assert.equal(rows.length,5);
  assert.equal(rows.reduce((total,row)=>total+row.inputTokens,0),1050);
  assert.equal(rows.reduce((total,row)=>total+row.outputTokens,0),150);
  assert.equal(rows.filter(row=>row.cost==null).length,1);
  assert.equal(rows.reduce((total,row)=>total+Math.round((row.cost??0)*100),0),128);
  const names={chat:"日常交流",work:"工作",reply:"直接回复",memory:"记忆整理"};
  assign("A18", {
    title:"五次模型请求的用量核算样本",
    columns:["请求","归属","测试回执条数","状态","输入","输出","测试费用"],
    values: rows.map(row=>[
      row.requestId, row.taskId ? (row.taskId==="one"?"任务一":"任务二") : names[row.phase],
      occurrences.get(row.requestId), row.status==="completed"?"完成":"失败",row.inputTokens,row.outputTokens,
      row.cost==null?"未知":row.cost.toFixed(2),
    ]),
  });
}
