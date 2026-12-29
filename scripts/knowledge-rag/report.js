
"use strict";
const $ = id => document.getElementById(id);
const {meta, cases, docs, runs, texts} = JSON.parse($("evidence").textContent);
const names=meta.groups, groups=Object.keys(names), labels={dev:"开发集",holdout:"留出集",all:"全部题目"};
const kinds={single:"单点事实",paraphrase:"同义改写",multi:"多处证据",table:"表格与代码",version:"版本冲突",noise:"长文与噪声",clarify:"歧义澄清",unanswerable:"无答案"};
const difficulties={easy:"简单",medium:"中等",hard:"困难"};
const colors={A:"var(--muted-foreground)",B:"color-mix(in srgb,var(--muted-foreground),var(--foreground) 20%)",C:"var(--info)",D:"var(--success)",E:"color-mix(in srgb,var(--warning) 78%,var(--foreground))"};
const sourceList=Object.values(docs);
const safe = value => String(value ?? "").replace(/[&<>"']/g,c=>({"&":"&amp;","<":"&lt;",">":"&gt;",'"':"&quot;","'":"&#39;"}[c]));
const number = (v,d=1) => Number.isFinite(v)?v.toLocaleString("zh-CN",{maximumFractionDigits:d}):"—";
const pct=(v,d=1)=>Number.isFinite(v)?number(v*100,d)+"%":"—";
const time=v=>!Number.isFinite(v)?"—":v<1000?number(v,1)+" ms":number(v/1000,2)+" s";
const add=arr=>arr.reduce((sum,v)=>sum+v,0);
const avg=arr=>arr.length?add(arr)/arr.length:null;
const vs=(r,key)=>r.map(o=>o.m[key]).filter(Number.isFinite);
const mean=(r,key)=>avg(vs(r,key));
const pr=(r,key)=>pct(mean(r,key));
const div=(n,k)=>k?n/k:null;
const median=v=>{const a=v.slice().sort((a,b)=>a-b),i=Math.floor(a.length/2);return a.length?(a.length%2?a[i]:(a[i-1]+a[i])/2):null};
const p95=v=>v.length?v.slice().sort((a,b)=>a-b)[Math.ceil(v.length*.95)-1]:null;
const uniq=arr=>[...new Set(arr)].sort();
const item=(g,short=false)=>`<span class="tone"><i class="dot" style="--c:${colors[g]}"></i>${g}${short?"":" "+safe(names[g])}</span>`;
const label=(s,c="")=>`<span class="pill ${c}">${safe(s)}</span>`;
const note=s=>`<p class="note">${s}</p>`;
const empty=()=>'<p class="empty">当前筛选条件下没有记录</p>';
const groupRows=(rows,keys=groups)=>keys.map(g=>[g,rows.filter(x=>x.g===g)]).filter(x=>x[1].length);
const denominator=rows=>meta.interim?rows.filter(r=>r.status!=="notRun"):rows;
const ratio=(rows,k="strictPass")=>{
 const n=denominator(rows).length;
 return n?`${add(vs(rows,k))} / ${n}`:"—";
};
const metric=(r,key,format=pct)=>{let values=vs(r,key);return values.length?`${format(avg(values))}<small class="n">n=${values.length}</small>`:"—"};
const spot=(title,stat,value)=>`<div class="stat"><div>${title}</div><strong>${stat}</strong><small>${value}</small></div>`;
const table=(headers,body,wrap=[],extra="")=>!body.length?empty():`<div class="scroller ${extra}"><table><thead><tr>${headers.map(x=>`<th scope="col">${x}</th>`).join("")}</tr></thead><tbody>${body.map(row=>`<tr>${row.map((x,i)=>`<td${wrap.includes(i)?' class="wraptext"':""}>${x??"—"}</td>`).join("")}</tr>`).join("")}</tbody></table></div>`;
const meter=(ratio,color="var(--primary)")=>`<span class="track"><i style="--c:${color};width:${Math.max(0,Math.min(100,(ratio||0)*100))}%"></i></span>`;
const switchOpts=(o,initial=true)=>[...(initial?[["",""]]:[]),...Object.entries(o)].map(([k,v])=>`<option value="${safe(k)}">${safe(v)}</option>`).join("");
const dictionary=a=>Object.fromEntries(a.map(v=>[v,v]));
const sourceButton=id=>`<button class="link" data-doc="${safe(id)}" type="button">${safe(id)} · ${safe(docs[id]?.title)}</button>`;
const count=(a,p)=>a.filter(p).length;
const subset=(rows,g)=>rows.filter(r=>r.g===g);
const refers=r=>cases[r.q];
let page=0, current=[], lastViewed=null;
const perPage=16;
const feedbackKey="rag-ratings-"+meta.feedbackId;
const ratings=new Map();
let saved=true;
try {
 const cached=JSON.parse(localStorage.getItem(feedbackKey)||"{}");
 for(const row of runs){
   const rating=cached[row.id]?.sha===row.answerSHA?cached[row.id].value:undefined;
   if(row.m.success&&Number.isInteger(rating)&&rating>=1&&rating<=5)ratings.set(row.id,rating);
 }
} catch {saved=false}
function reviewFeedback(){
 const values=current.map(r=>ratings.get(r.id)).filter(Number.isFinite);
 const summary=values.length?number(avg(values),2)+" / 5，"+values.length+" 条人工反馈":"未采集，0 条人工反馈";
 $("feedback").innerHTML="<strong>"+summary+"</strong>"+note("仅统计当前筛选结果。在逐题核对中选择 1 到 5 分，可清除个人评分。"+
    (saved?"评分仅保存在当前浏览器。":"当前浏览器未开放本地存储，评分仅在本次打开期间有效。")+"导出筛选结果时会包含评分。");
}
function reviewControl(row){
 if(!row.m.success)return "";
 return '<div class="controls"><label>人工满意度<select id="rating" aria-label="人工满意度"><option value="">未评分</option>'+
  [1,2,3,4,5].map(n=>'<option value="'+n+'"'+(ratings.get(row.id)===n?" selected":"")+'>'+n+' 分</option>').join("")+
  '</select></label><span class="note" id="saved-note" role="status">1 分很不满意，5 分很满意</span></div>';
}
document.addEventListener("change",event=>{
 if(event.target.id!=="rating"||!lastViewed)return;
 const v=Number(event.target.value);
 if(Number.isInteger(v)&&v>=1&&v<=5)ratings.set(lastViewed,v);else ratings.delete(lastViewed);
 try {
   localStorage.setItem(feedbackKey,JSON.stringify(Object.fromEntries(runs.filter(r=>ratings.has(r.id)).map(r=>[r.id,{sha:r.answerSHA,value:ratings.get(r.id)}]))));
   saved=true;
 }catch{saved=false}
 $("saved-note").textContent=(v?"已记录 "+v+" 分":"已清除该题评分")+(saved?"":"，仅本次有效");
 reviewFeedback();
});

const exposed=new Set([...(meta.tests.previousProtocol?.records||[]), ...(meta.tests.cpuDiagnostic?.records||[])].map(r=>r.q));
if(exposed.size){
  labels.fresh="留出集（排除诊断题）";
  $("split").add(new Option(labels.fresh,"fresh"));
}
const modes=Object.fromEntries(meta.phases.map(v=>[v,v==="full"?"完整语料":"非 PDF 首轮"]));
const choices=[
 ["scheme","全部方案",Object.fromEntries(groups.map(g=>[g,g+" "+names[g]])),(r,v)=>r.g===v],
 ["library","全部知识库",meta.libraries,(r,v)=>refers(r).knowledgeBaseIds.includes(v)],
 ["domain","全部领域",dictionary(uniq(sourceList.map(s=>s.domain))),(r,v)=>refers(r).domains.includes(v)],
 ["formatSelect","全部格式",Object.fromEntries(uniq(sourceList.map(s=>s.format)).map(v=>[v,v==="md"?"Markdown":v.toUpperCase()])),(r,v)=>refers(r).formats.includes(v)],
 ["kind","全部题型",kinds,(r,v)=>refers(r).kind===v],
 ["difficulty","全部难度",difficulties,(r,v)=>refers(r).difficulty===v],
 ["issue","全部结果",{"seen":"仅已运行","pass":"规则通过","fail":"规则未通过","unjudged":"未获裁判分",...dictionary(uniq(runs.flatMap(r=>r.flags)))},(r,v)=>v==="seen"?r.status!=="notRun":v==="pass"?r.m.strictPass===1:v==="fail"?r.m.strictPass===0:v==="unjudged"?r.m.success&&!r.judge:r.flags.includes(v)]
];
$("filters").innerHTML=choices.map(([id,name,o])=>`<select id="${id}" aria-label="${name}"><option value="">${name}</option>${switchOpts(o,false)}</select>`).join("");
$("phase").innerHTML=switchOpts(modes,false);
$("phase").value=meta.phases.at(-1);
if(meta.interim){
 $("split").value="all";
 document.querySelector("h1").textContent="验收快照 · 测评进行中";
 const tip=document.createElement("p");tip.className="note";
 tip.textContent="这里保留当前快照，刷新页面查看最新的逐题记录。约每分钟发布一次。尚未执行的样本只计入计划数。";
 $("headline").after(tip);
}
$("made").textContent=new Date(meta.timestamp).toLocaleString("zh-CN",{hour12:false});
$("env").textContent=`${meta.platform}  /  ${meta.route==="agent"?"Rust + TypeScript Agent":"Rust Chat"}  /  Qwen3-1.7B`;
const matching=()=>{
  const term=$("search").value.trim().toLocaleLowerCase();
  return runs.filter(r=>r.phase===$("phase").value&&($("split").value==="all"||refers(r).split===$("split").value||($("split").value==="fresh"&&refers(r).split==="holdout"&&!exposed.has(r.q)))
   &&choices.every(([key,,,test])=>!$(key).value||test(r,$(key).value))&&(!term||[r.id,r.answer,refers(r).answer,refers(r).question,...refers(r).sourceDocumentIds.flatMap(id=>[id,docs[id]?.title])].join(" ").toLocaleLowerCase().includes(term)));
};
function paired(rows,first,last,metric){
 const before=new Map(subset(rows,first).map(r=>[r.q,r.m[metric]]));
 const paired=subset(rows,last).filter(r=>Number.isFinite(before.get(r.q))&&Number.isFinite(r.m[metric]));
 const diff=paired.map(r=>r.m[metric]-before.get(r.q));
 const wins=count(diff,d=>d>0), losses=count(diff,d=>d<0);
 const delta=avg(diff);
 return {wins,losses,n:diff.length,changes:diff.length?`${delta>0?"+":""}${number(100*delta)} 个百分点`:"无配对样本"};
}
function overview(rows){
 const a=subset(rows,"B"), d=subset(rows,"D"), c=subset(rows,"C");
 const selected=rows.filter(r=>"BCD".includes(r.g));
 const pairedEnd=paired(rows,"B","D","strictPass");
 const q=uniq(rows.map(o=>o.q));
 const completed=count(rows,r=>r.m.success);
 const seen=count(rows,r=>r.status!=="notRun");
 const inventory=$("phase").value==="full"?sourceList:sourceList.filter(x=>x.format!=="pdf");
 const ready=inventory.filter(x=>x.status==="completed");
 const attested=count(selected,r=>r.wire&&!r.wire.anomaly.length);
 const phase=modes[$("phase").value]+ " · "+labels[$("split").value];
 const suffix=pairedEnd.n?`D 与 B 配对 ${pairedEnd.n} 题，规则通过率变化 ${pairedEnd.changes}，改善 ${pairedEnd.wins} 题，回退 ${pairedEnd.losses} 题。`:"暂无 B 与 D 的同题比较。";
 $("headline").textContent=`${phase}，当前 ${q.length} 题，共 ${rows.length} 个计划样本。已运行 ${seen} 个，取得有效输出 ${completed} 个。${suffix}`;
 $("cards").innerHTML=spot("本轮成功入库",`${ready.length} / ${inventory.length}`,`${add(ready.map(d=>d.chunks))} 个片段 · ${Object.keys(meta.libraries).length} 个库`)+
 spot("B → D · 入模召回率",`${pr(a,"recall@sent")} → ${pr(d,"recall@sent")}`,`C 混合 ${pr(c,"recall@sent")} · 有标准证据题`)+
 spot(meta.interim?"D 组 · 已运行中通过":"D 组 · 规则通过",d.length?ratio(d):"—",`B ${a.length?ratio(a):"—"} · C ${c.length?ratio(c):"—"}`)+
 spot("D 组 · 首字中位数",time(median(vs(d,"firstMs"))),`端到端 P95 ${time(p95(vs(d,"wallElapsedMs")))}`);
 $("outcomes").innerHTML=table(["方案","计划","已运行","有效","失败","未运行","规则通过",meta.interim?"已运行通过率":"计划通过率"],groupRows(rows).map(([g,s])=>{
    const ran=count(s,r=>r.status!=="notRun"),ok=count(s,r=>r.m.success);
    const rate=div(add(vs(s,"strictPass")),denominator(s).length);
    return [item(g,true),s.length,ran,ok,ran-ok,s.length-ran,ratio(s),
    rate===null?"—":`<span class="meter">${meter(rate,colors[g])}${pct(rate)}</span>`];
 }))+
  note((meta.interim?"阶段快照的通过率以已运行样本为分母，含执行失败。未运行项暂不计分。":"最终通过率以计划数为分母，包含执行失败与未运行项。")+"A 不要求引文，E 仅提供标准原文，两组用于诊断生成表现。");
 const formatRows=["md","pdf"].map(f=>{
  const orig=inventory.filter(s=>s.format===f);
  const tests=selected.filter(r=>refers(r).formats.includes(f));
  return [f==="md"?"Markdown":"PDF",orig.length?`${count(orig,s=>s.status==="completed")} / ${orig.length}`:"本轮未纳入",tests.length?ratio(tests):"—",metric(tests,"recall@sent")];
 });
 const checked=rows.filter(r=>r.audit);
 const faults=checked.filter(r=>r.m.confirmedFault);
 const reviewed=checked.length?note(`AI 定向核对 <b>${checked.length}</b> 组，确认错引或无据断言 <b>${faults.length}</b> 组。原规则通过 ${count(rows,r=>r.m.strictPass)} 组，扣除已核实错误后至多 ${count(rows,r=>r.m.afterAudit)} 组。未逐项核对的回答仍可能有误。`):"";
 const issueCounts=uniq(rows.flatMap(r=>r.flags)).map(k=>[k,count(rows,r=>r.flags.includes(k))]).sort((a,b)=>b[1]-a[1]);
 $("format").innerHTML=reviewed+table(["格式","本轮入库","选中检索组通过","入模召回"],formatRows)+
 note(`已按实际 HTTP 请求核对的检索样本 <b>${attested} / ${count(selected,r=>r.status!=="notRun")}</b>。格式按涉及该来源的题目统计，可重叠。`)+
 (issueCounts.length?`<div class="taglist">${issueCounts.slice(0,5).map(([k,v])=>`<button type="button" data-issue="${safe(k)}">${safe(k)} ${v}</button>`).join("")}</div>`:note("当前样本没有记录需复核的规则标记。"));
}


function drawCurve(rows){
 const key=$("curve").value;
 const k=[1,3,5,10];
 const curve=groupRows(rows,["B","C","D"]).map(([g,s])=>[g,k.map(x=>mean(s,`${key}@${x}`))]).filter(([,v])=>v.some(Number.isFinite));
 const x=i=>52+i*145,y=v=>168-v*148;
 if(!curve.length){$("chart").innerHTML=empty();return}
 const axis=[0,.25,.5,.75,1].map(v=>`<text x="39" y="${y(v)+4}" text-anchor="end">${pct(v,0)}</text><path d="M47 ${y(v)}H505" stroke="var(--border)" stroke-width="1" />`).join("");
 const lines=curve.map(([g,values],j)=>{
  const points=values.map((v,i)=>Number.isFinite(v)?`${x(i)},${y(v)}`:null).filter(Boolean);
  return `<polyline fill="none" stroke="${colors[g]}" stroke-width="2.5" stroke-dasharray="${j===1?"7 4":j===2?"2 4":"none"}" points="${points.join(" ")}" />`+
   values.map((v,i)=>Number.isFinite(v)?`<circle cx="${x(i)}" cy="${y(v)}" r="${6-j*1.6}" fill="var(--card)" stroke="${colors[g]}" stroke-width="2"><title>${names[g]} · ${key}@${k[i]} ${pct(v,2)}</title></circle>`:"").join("");
 }).join("");
 $("chart").innerHTML=`<svg class="chart" viewBox="0 0 527 200" role="img" aria-label="${safe(key)} 排名曲线"><desc>${safe(curve.map(([g,v])=>g+" "+v.map(z=>pct(z)).join(" ")).join("。"))}</desc>${axis}${lines}${k.map((v,i)=>`<text x="${x(i)}" y="191" text-anchor="middle">K = ${v}</text>`).join("")}</svg>`+
 `<div class="legend">${curve.map(([g])=>item(g)).join("")}</div>`+
 `<details><summary class="note">查看曲线数值与分母</summary>${table(["组",...k.map(v=>"K = "+v)],groupRows(rows,["B","C","D"]).map(([g,s])=>[item(g,true),...k.map(v=>metric(s,`${key}@${v}`))]))}</details>`;
}
function precisionGuide(selected){
 const eligible=uniq(selected.flatMap(([,s])=>s.filter(r=>Number.isFinite(r.m["precision@3"])).map(r=>r.q)));
 if(!eligible.length)return "";
 const sizes=eligible.map(q=>new Set(cases[q].evidence.map(e=>e.group)).size).filter(n=>n>0);
 const cap=add(sizes.map(n=>Math.min(3,n))),total=3*sizes.length;
 const needed=[...new Set(sizes)].sort((a,b)=>a-b).map(n=>count(sizes,x=>x===n)+" 题需 "+n+" 组").join("，");
 const p1=selected.map(([g,s])=>{
   const v=vs(s,"precision@1");
   return v.length?g+" "+pct(avg(v),2)+"（"+add(v)+"/"+v.length+"）":"";
 }).filter(Boolean).join("　");
 return note("<strong>如何理解精确率</strong>　"+sizes.length+" 道有标准证据的题，"+needed+
   "。每个证据组只计一次，固定取 3 条时，Precision@3 的上限为 "+cap+" / "+total+" = "+pct(div(cap,total),2)+
   "。少送入无关片段可改善实际返回精度。<br>首条命中率 Precision@1　"+p1);
}
function quality(rows){
 const selected=groupRows(rows,["B","C","D"]);
 $("selected-count").textContent=`${uniq(rows.map(r=>r.q)).length} 道题 · ${rows.length} 个样本`;
 drawCurve(rows);
 $("retrieval").innerHTML=table(["方案","Recall@3","Precision@3","MRR@10","nDCG@3"],selected.map(([g,s])=>[item(g,true),...["recall@3","precision@3","rr@10","ndcg@3"].map(k=>metric(s,k))]))+
 table(["组","平均入模数","入模召回","实际返回精度","无答案误召回"],selected.map(([g,s])=>[item(g,true),metric(s,"actualK",v=>number(v,2)),metric(s,"recall@sent"),metric(s,"returnedPrecision@sent"),metric(s,"falseRetrieval")]))+
 table(["组","首检 P50","累计 P50","含补查唯一片段","含补查召回","任一次误召回"],selected.map(([g,s])=>[
    item(g,true),time(median(vs(s,"firstRetrievalMs"))),time(median(vs(s,"retrievalMs"))),
    metric(s,"uniqueSent",v=>number(v,2)),metric(s,"recall@union"),metric(s,"falseRetrievalAny")]))+
 note("前两表按第一次检索计分。入模列只计实际发送的片段。累计耗时包含补查。含补查的召回率按本轮所有编号去重后计算。无证据题单列，n 是有效评分数。")+precisionGuide(selected);
 const roll=groupRows(rows);
 const weighted=(s,num,den)=>{const good=s.filter(r=>Number.isFinite(r.m[num])&&r.m[den]>0);const total=add(vs(good,den));return total?`${pct(add(vs(good,num))/total)}<small class="n">n=${total}</small>`:"—"};
 $("generation").innerHTML=table(["方案","上下文相关","声明忠实度","回答相关性","要点覆盖","事实与动作","简洁性","精确匹配","BLEU-4","ROUGE-L"],roll.map(([g,s])=>[
  item(g),metric(s,"contextRelevance"),weighted(s,"supportedClaims","claimCount"),...["answerRelevance","points","ruleCorrect","conciseness","exactMatch","bleu","rougeL"].map(k=>metric(s,k))]))+
  table(["组","编号有效率","引文支持率","结论引文覆盖","标准依据覆盖","正确拒答","正确澄清","裁判覆盖有效输出"],roll.map(([g,s])=>[
    item(g),metric(s,"validCitations"),weighted(s,"coveredClaims","attributedClaims"),weighted(s,"coveredClaims","claimCount"),
    metric(s,"citationCoverage"),metric(s,"abstain"),metric(s,"clarify"),`${count(s,r=>r.judge)} / ${count(s,r=>r.m.success)}`]))+
  note("忠实度和两项声明引用指标以声明数为分母，其他指标按有效题逐题平均。事实与动作按必答要点、禁答项及拒答或澄清行为核对。声明由独立模型拆分，支持引文须可回查。没有可核验声明标 —。");
 const slices=Object.entries(kinds).map(([k,v])=>[v,r=>refers(r).kind===k]);
 slices.push(["跨知识库",r=>refers(r).knowledgeBaseIds.length>1],["Markdown",r=>refers(r).formats.includes("md")],["PDF",r=>refers(r).requiresPdf],
 ["文档内干扰指令",r=>refers(r).sourceDocumentIds.some(id=>docs[id]?.adversarial)]);
 $("robustness").innerHTML=table(["切片","题量",...roll.map(([g])=>item(g))],slices.map(([name,test])=>{
  const matches=rows.filter(test);
  if(!matches.length)return null;
  return [name,uniq(matches.map(r=>r.q)).length,...roll.map(([,s])=>{const sub=denominator(s.filter(test));return sub.length?`${pct(div(add(vs(sub,"strictPass")),sub.length))} <small class="n">${ratio(sub)}</small>`:"—"})];
 }).filter(Boolean))+note((meta.interim?"快照按已运行样本计算通过率。":"按全部计划样本计算通过率。")+"前八项为互斥题型，跨库、来源格式及干扰指令可与题型重叠。");
}
function performanceView(rows){
 const summary=groupRows(rows), stages=[["embeddingMs","查询向量化"],["searchMs","搜索"],["rerankMs","重排"],["firstRetrievalMs","首次检索"],["additionalRetrievalMs","补查累计"],["retrievalMs","检索总计"],["firstMs","首字"],["promptMs","提示处理"],["decodeMs","输出解码"],["elapsedMs","宿主问答"],["wallElapsedMs","端到端实耗"],["dispatchWallMs","分派至回收"],["judgeMs","独立评审"]];
 const tr=summary.flatMap(([g,s])=>stages.map(([k,name])=>{
  const v=vs(s,k);
  if(!v.length||(k==="rerankMs"&&g!=="D"))return null;
  return [item(g),name,number(v.length),time(median(v)),time(p95(v)),time(Math.max(...v))];
 }).filter(Boolean));
 const total=(s,key)=>{const a=vs(s,key);return a.length?`${number(add(a),0)}<small class="n">n=${a.length}</small>`:"—"};
 $("latency").innerHTML=table(["方案","已运行 / 计划","规则通过","扣已知错误后","宿主 360 秒内","实耗 360 秒内","超原时限","中止超时","内部摘要","宿主失败尝试"],summary.map(([g,s])=>[
   item(g),count(s,r=>r.status!=="notRun")+" / "+s.length,ratio(s),ratio(s,"afterAudit"),ratio(s,"onTimePass"),ratio(s,"wallOnTimePass"),count(s,r=>r.m.overReference===1),
   count(s,r=>r.code==="test.timeout"),total(s,"summaryCalls"),total(s,"hostFailedCalls")]))+
  note("保留原规则结果，另列扣除已知错误后的上限。两个 360 秒列都以原规则为准，分别按宿主计时和实际经过时间判断。20 路压力测试采用 1,800 秒宿主观察窗。内部摘要与失败尝试已包含在总用量中。")+
  table(["方案","首字中位数","端到端中位数","P95","最差","请求次数","输入 Token","输出 Token","裁判输入","裁判输出"],summary.map(([g,s])=>{
  const elapsed=vs(s,"wallElapsedMs");
  return [item(g),time(median(vs(s,"firstMs"))),time(median(elapsed)),time(p95(elapsed)),elapsed.length?time(Math.max(...elapsed)):"—",
   ...["requests","billedInput","billedOutput","judgeTotalInput","judgeTotalOutput"].map(k=>total(s,k))];
 }))+note("宿主问答使用单调时钟，收到终态或澄清面板时停止。端到端实耗按每题 UTC 时间戳之差计算，包含会话准备、持久化回读和证据核验。分派至回收还含测试进程的创建与退出。请求计数包含补查和重试。评审与生成并行执行，评审时间不计入问答耗时。Token 来自本机推理端实际回执，评审包含有回执的重试，复用不重复计费，缺失回执不补估。本机模型没有可核实单价，费用未计。")+
 table(["组","完整同文重复","提议补查","补查回执","提议读文件","读文件回执","读取完成","读取失败"],summary.map(([g,s])=>[item(g),
    ...["sameBody","modelSearches","supplementary","modelReads","readReceipts","completedReads","failedReads"].map(k=>total(s,k))]))+
 note("同文重复按单次问答中模型请求体哈希完全相同的额外请求计算。提议按流式回包中出现的工具调用计数。回执从已存消息读取。无回执不能证明工具执行过。补查不含宿主首检。读取仅计 read 和 read_file。")+
 `<details><summary class="note">展开各阶段耗时</summary>${table(["方案","阶段","有效样本","中位数","P95","最差"],tr)}</details>`;
}
function questionTable(){
 const total=Math.max(1,Math.ceil(current.length/perPage));
 page=Math.min(Math.max(page,0),total-1);
 $("paging").innerHTML=`<span class="faint">${current.length} 项 · ${page+1} / ${total} 页</span><button type="button" data-page="-1" ${page?"":"disabled"}>上一页</button><button type="button" data-page="1" ${page<total-1?"":"disabled"}>下一页</button>`;
 const order=meta.interim?current.slice().sort((a,b)=>Number(a.status==="notRun")-Number(b.status==="notRun")):current;
 const rows=order.slice(page*perPage,(page+1)*perPage);
 $("questions").innerHTML=table(["编号","方案","问题","检索召回","要点覆盖","用时","规则判定"],rows.map(r=>[
   safe(r.q),item(r.g,true),`<button type="button" class="link" data-id="${safe(r.id)}">${safe(refers(r).question)}</button>`,pct(r.m["recall@sent"]),pct(r.m.points),time(r.m.wallElapsedMs),
   r.m.confirmedFault?label(r.audit.finding,"bad"):r.m.strictPass?label("规则通过","ok"):label(r.flags[0]||"未通过",r.status==="notRun"?"warn":"bad")]),[2]);
}
function refresh(){
 current=matching();page=0;
 overview(current);quality(current);performanceView(current);questionTable();reviewFeedback();
}


function showPanel(title,html){
 $("dialog-title").textContent=title;
 $("details").innerHTML=html;
 if(!$("viewer").open)$("viewer").showModal();
 $("viewer").scrollTop=0;
 $("dismiss").focus({preventScroll:true});
}
function raw(t){return `<pre>${safe(JSON.stringify(t,null,2))}</pre>`}
function passageText(hit){return hit&&texts[hit.text]!=null?texts[hit.text]:""}
function showDocument(id,where){
 const doc=docs[id];if(!doc)return;
 let value=safe(doc.text||doc.error||"尚无已核验解析文本");
 if(doc.text&&where?.length===2){
   const [left,right]=where;
   if(Number.isInteger(left)&&Number.isInteger(right)&&left>=0&&left<right&&right<=doc.text.length){
    value=safe(doc.text.slice(0,left))+"<mark>"+safe(doc.text.slice(left,right))+"</mark>"+safe(doc.text.slice(right));
   }
 }
 const previous=lastViewed?`<button class="link" data-id="${safe(lastViewed)}">← 返回题目</button>`:"";
 showPanel(`${id} · ${doc.title}`,previous+`<div class="taglist">${[doc.format.toUpperCase(),meta.libraries[doc.knowledgeBaseId],doc.domain,doc.version,doc.engine,doc.status].filter(Boolean).map(s=>`<span>${safe(s)}</span>`).join("")}</div>`+
 note(`${safe(doc.path)}<br>SHA-256 ${safe(doc.sha256)}`)+
 table(["阶段","状态","实际耗时"],doc.stages.map(s=>[safe(s.stage),safe(s.status),time(s.ms)]))+
 `<h3>解析原文</h3><div class="block pre">${value}</div>`);
 const mark=$("details").querySelector("mark");
 if(mark)mark.scrollIntoView({block:"center"});
}
function inspectQuestion(tag){
 const row=runs.find(o=>o.id===tag);if(!row)return;
 lastViewed=row.id;
 const q=refers(row), m=row.m;
 const tags=[names[row.g],kinds[q.kind],difficulties[q.difficulty],labels[q.split],...q.knowledgeBaseIds.map(id=>meta.libraries[id]),...q.formats,...q.domains];
 const refMap=Object.entries(row.refs);
 const actual=safe(row.answer||row.error||"未取得文本回答").replace(/\[K([1-9]\d*)\]/g,(x,n)=>Object.hasOwn(row.refs,n)
   ?`<button class="link" type="button" data-jump="ref-${n}">${x}</button>`:`<span class="bad">${x}〔无对应证据〕</span>`);
 let html=`<h3>${safe(q.question)}</h3><div class="taglist">${tags.map(s=>`<span>${safe(s)}</span>`).join("")}</div>`;
 html+=`<div class="two"><div class="block"><h4>标准答案</h4><div class="pre">${safe(q.answer)}</div>${note("必答要点　"+safe(q.keyPoints.join(" · ")||"无"))}${note("禁答项　"+safe(q.forbidden.join(" · ")||"无"))}</div>`+
 `<div class="block"><h4>实际回答　${label(row.status,row.m.success?"ok":"bad")}</h4><div class="pre">${actual}</div>${row.code?note(safe(row.code)):""}</div></div>`;
 html+=`<div class="inline">${m.confirmedFault?label("复核不通过","bad"):m.strictPass?label("规则通过","ok"):label("规则未通过","bad")}${safe(row.flags.join(" · "))}</div>`;
 if(row.audit)html+="<h3>AI 定向复核</h3>"+note(safe(row.audit.reason))+
   note("原规则"+(m.strictPass?"通过":"未通过")+"。保留冻结判分，已确认的错引和无据断言按验收失败处理。");
 html+=note("宿主问答 "+time(m.elapsedMs)+" · 端到端实耗 "+time(m.wallElapsedMs)+" · 分派至回收 "+time(m.dispatchWallMs));
 html+=reviewControl(row);
 html+=table(["入模召回","要点覆盖","引文覆盖","编号有效率","声明忠实度","端到端耗时"],[
   [pct(m["recall@sent"]),pct(m.points),pct(m.citationCoverage),pct(m.validCitations),pct(m.faithfulness),time(m.wallElapsedMs)]]);
 html+=note(`命中要点　${safe(m.keyHits?.join("、")||"无")}　　触发禁答项　${safe(m.forbiddenHits?.join("、")||"无")}　　无效编号　${safe(m.invalid?.map(v=>"K"+v).join("、")||"无")}`);
 html+="<h3>标准证据</h3>"+(q.evidence.length?table(["来源","位置","证据组","相关度","原文"],q.evidence.map(e=>[
    sourceButton(e.documentId),safe(e.location),safe(e.group),e.grade,safe(e.quote)]),[1,4]):note("该题没有可用标准证据，单独检查拒答与误召回。"));
 html+="<h3>实际入模证据</h3>";
 html+=refMap.length?`<div class="sources">${refMap.map(([n,ref])=>{
  const hit=row.receipts.flatMap(r=>r.hits).find(h=>String(h.citation)===n);
  const opener=hit?`<button class="link" type="button" data-doc="${safe(ref.doc)}" data-left="${safe(hit.startOffset)}" data-right="${safe(hit.endOffset)}">定位到原文</button>`:sourceButton(ref.doc);
  return `<details id="ref-${safe(n)}" ${m.citations?.includes(+n)?"open":""}><summary>[K${safe(n)}]　${safe(ref.doc)} · ${safe(docs[ref.doc]?.title)}　${safe(hit?.location)}　${ref.groups.length?"符合标准证据":"其余片段"}</summary><div class="pre">${safe(passageText(ref))}</div>${opener}</details>`;
 }).join("")}</div>`:note("没有入模片段。");
 row.receipts.forEach((receipt,i)=>{
   const hitRows=receipt.hits.slice().sort((a,b)=>(a.rerankRank??Infinity)-(b.rerankRank??Infinity)||a.rank-b.rank);
   html+=`<h3>${i?"补查 "+i:"首次检索"} · ${safe(receipt.query)}</h3>`;
   html+=note(receipt.timings.map((v,i)=>["向量化","检索","重排","合计"][i]+" "+time(v)).join("　"));
   if(receipt.warnings.length)html+=note(receipt.warnings.map(safe).join("　"));
   html+=table(["召回排名","原分","重排名次","重排分","编号","来源","候选内容与位置"],hitRows.map(h=>[
     h.rank,number(h.score,4),h.rerankRank??"—",number(h.rerankScore,4),
     h.citation?`<button class="link" data-jump="ref-${h.citation}">[K${h.citation}]</button>`:"—",
     `<button class="link" data-doc="${safe(h.doc)}" data-left="${safe(h.startOffset)}" data-right="${safe(h.endOffset)}">${safe(h.doc)}</button>`,
     `<details><summary>${safe(h.location)} · 片段 ${h.chunkIndex+1}</summary><div class="pre">${safe(passageText(h))}</div>${note(safe(h.version))}</details>`]),[6]);
   html+=`<details><summary>本次选库与实际生效参数</summary>${raw({libraries:receipt.libraries,options:receipt.effective})}</details>`;
 });
 html+="<h3>独立评审</h3>";
 if(row.judge){
  const j=row.judge;
  html+=`<p>${safe(j.reason)}</p>`+note(`按入模编号排序的片段相关性 ${safe(j.context.join("、")||"—")}　回答相关性 ${j.answer} / 2${row.reused?"　相同输入复用判分":""}`);
  const claims=j.claims.filter(v=>!["澄清","拒答"].includes(v.kind));
  html+=claims.length?table(["回答中的声明","原文支持","判据引文","实际引文覆盖","冗余"],claims.map((v,i)=>[
    safe(v.text),row.facts[i]?.supported?safe((v.sources||[v.source]).map(n=>"[K"+n+"]").join("、")):"未核实",v.quote?"<details><summary>展开评审原文</summary>"+safe(v.quote)+"</details>":"—",row.facts[i]?.covered?"是":"否",row.facts[i]?.extra?"是":"否"]),[0,2]):note("无可核验的事实声明。");
  if(m.reviewFlags?.length)html+=note("复核标记　"+safe(m.reviewFlags.join("；")));
 } else html+=note("未得到有效评审，未计入裁判均值。");
 if(row.judgeLog?.length)html+=`<details><summary>评审请求、耗时与复用依据</summary>${raw(row.judgeLog)}</details>`;
 html+="<h3>耗时与请求核验</h3>"+note("生成并发 "+number(m.concurrency,0)+" 路"+(Number.isInteger(m.lane)?" · 通道 "+(m.lane+1):""))+table(["检索","首字","提示处理","解码","端到端","输入 / 输出 Token","裁判 Token"],[
   [time(m.retrievalMs),time(m.firstMs),time(m.promptMs),time(m.decodeMs),time(m.elapsedMs),`${number(m.billedInput)} / ${number(m.billedOutput)}`,
    `${number(m.judgeInputTokens)} / ${number(m.judgeOutputTokens)}`]]);
 if(row.m.observationSeconds)html+=note("原始时限 360 秒，压力测试观察窗口 "+number(row.m.observationSeconds,0)+" 秒。本条"+(row.m.overReference?"已超出原始时限。":"未超出原始时限。"));
 if(row.wire?.hostSteps)html+=table(["宿主步骤","类型","宿主状态","输入 Token","输出 Token","知识库工具","耗时"],row.wire.hostSteps.map((s,i)=>{
   const r=row.wire.requestsDetail[i];
   return [s.step,s.kind==="summary"?"上下文摘要":"Agent",s.outcome==="completed"?"完成":"失败",s.input,s.output,
     r.knowledgeTool?"可用":"未加载",time(r.elapsedMs)];
 }))+note("仅在宿主步骤与 HTTP 请求顺序、输入和输出 Token 逐条吻合时显示。摘要不装载工具，耗时与用量计入总计。失败尝试和原始检查标记保留在明细内。");
 if(row.wire)html+=table(["同文重复","提议补查","补查回执","提议读文件","读文件回执","读取完成","读取失败"],[
   ["sameBody","modelSearches","supplementary","modelReads","readReceipts","completedReads","failedReads"].map(k=>number(m[k],0))]);
 html+=`<details><summary>逐项核对工具、请求与完整指标</summary>${raw({id:row.id,verified:row.verified,tools:row.tools,request:row.wire,metrics:m})}</details>`;
 showPanel(`${row.q} · ${names[row.g]}`,html);
}


function inventory(){
 const independent=$("preflight-review");
 if(meta.reviews?.length){
   independent.hidden=false;
   const titles={...labels,markdown:"涉及 Markdown",pdf:"涉及 PDF"};
   const grid=(review,key)=>{
     const slice=review.cohorts[key],matches=review.checks;
     const positive=slice.positive, cap=div(slice.units,3*positive);
     const caption=safe(modes[review.phase])+" · "+safe(titles[key])+" · "+slice.questions+" 题";
     const rows=slice.groups.map(s=>{
       const v=s.fields,no=v.falseRetrieval;
       return [item(s.group),s.successes+" / "+s.count,v["recall@3"]?.n??0,pct(v["precision@1"]?.mean),
        pct(v["recall@3"]?.mean),pct(v["precision@3"]?.mean),number(v["rr@10"]?.mean,4),
        number(v["ndcg@3"]?.mean,4),pct(v["recall@sent"]?.mean),pct(v["returnedPrecision@sent"]?.mean),
        v["returnedPrecision@sent"]?.n??0,no?Math.round(no.mean*no.n)+" / "+no.n:"—",
        time(v.retrievalMs?.p50),time(v.retrievalMs?.p95)];
     });
     return '<details'+(key==="all"?" open":"")+'><summary>'+caption+'</summary>'+
      table(["方案","成功 / 计划","计分题","P@1","召回@3","精度@3","MRR@10","nDCG@3","入模召回","返回精度","有返回的正例","无证据误召回","P50","P95"],rows)+
      note("按 "+positive+" 道有证据题计算，固定 3 个位置的精度理论上限为 "+pct(cap)+"。无可用片段的正例在返回精度中不计，在入模召回中计零。")+
      (key==="all"?note("本次导出时，已与正式问答的首轮检索逐项核对。相同 "+matches.same+" 组，差异 "+matches.different.length+" 组，缺失 "+matches.unavailable.length+" 组。"):"")+
      "</details>";
   };
   independent.innerHTML="<h3>独立检索复核</h3>"+
     note("本表使用相同题面、知识库和参数直接检索，未调用回答模型，不计入问答完成数。表内各子集独立统计，不随下方筛选变化。")+
     meta.reviews.map(r=>Object.keys(r.cohorts).map(k=>grid(r,k)).join("")).join("");
 }
 const ready=sourceList.filter(d=>d.status==="completed"), formats=Object.entries(meta.corpus.documents.format);
 const countStage=s=>add(meta.ingest.filter(t=>t.pdf===s).map(t=>t.ms));
 $("corpus").innerHTML=`<div class="output">${formats.map(([name,total])=>`<div><span>${name==="md"?"Markdown":safe(name.toUpperCase())}</span>${meter(total/sourceList.length)}<strong>${total} 份</strong></div>`).join("")}</div>`+
 note(`${Object.keys(meta.corpus.documents.domain).length} 个领域 · ${Object.keys(meta.libraries).length} 个库 · ${meta.corpus.markdownQuestions} 道题涉及 Markdown，其中 ${meta.corpus.markdownEvidenceQuestions} 道有正向 Markdown 证据。`);
 const anchorTotal=add(ready.map(d=>d.anchorCount)), countNon=count(ready,d=>d.format!=="pdf"),pdfTime=countStage(true);
 $("funnel").innerHTML=table(["检查点","实测结果"],[
  ["正式来源",`${sourceList.length} 份合成文件`],
  ["完成解析及入库",`${ready.length} / ${sourceList.length}`],
  ["非 PDF",`${countNon} / ${count(sourceList,d=>d.format!=="pdf")}`],
  ["切片 / 实际向量点",`${add(ready.map(d=>d.chunks))} / ${add(ready.map(d=>d.points||0))}`],
  ["解析原文命中",`${add(ready.map(d=>d.parsedCount))} / ${anchorTotal}`],
  ["切片命中",`${add(ready.map(d=>d.pointCount))} / ${anchorTotal}`],
  ["非 PDF 处理总计",`${time(countStage(false))} · ${number(div(countNon*1000,countStage(false)),2)} 份/秒`],
  ["PDF 处理总计",pdfTime?time(pdfTime):"未运行"]])+
 note("计时包含正式批次的重试，不包含准备模型和启动服务。按来源去重，失败来源保留在分母中。");
 $("source-list").innerHTML=table(["原始来源","领域","格式","解析器","状态","片段","向量点","匹配锚点","耗时"],sourceList.map(d=>[
  sourceButton(d.documentId),safe(d.domain),safe(d.format.toUpperCase()),safe(d.engine)||"—",d.status==="completed"?label("完成","ok"):label(d.status==="failed"?"失败":"未运行","bad"),
  d.chunks??"—",d.points??"—",`${d.pointCount} / ${d.anchorCount}`,time(d.ms)]),[0],"tall");
 const pdfs=sourceList.filter(d=>d.format==="pdf"), p=meta.tests.pdf||{};
 const types={scan:"扫描件",text:"文本 PDF",complex:"复杂版面"};
 const qids=id=>Object.values(cases).filter(c=>c.sourceDocumentIds.includes(id)).map(c=>c.questionId).join("、");
 $("pdf-summary").innerHTML=`<p>PDF 独立通过 ${count(pdfs,d=>d.status==="completed"&&d.engine?.toLowerCase()==="mineru")} / ${pdfs.length}。${safe(p.summary||"专项尚未完成，非 PDF 结果独立保留。")}</p>`+
  table(["来源","类型","状态","题号","页码 / 定位","原文锚点","用时","问题或核对结果"],pdfs.map(d=>{
    const check=p.files?.[d.documentId]||{};
    return [sourceButton(d.documentId),safe(types[d.pdfType]),d.status==="completed"?label("已入库","ok"):label(d.status==="failed"?"失败":"未运行","warn"),safe(qids(d.documentId)),safe(check.location)||"未验证",`${d.pointCount} / ${d.anchorCount}`,time(d.ms),safe(d.error||check.note||"—")];
  }),[0,7])+note("仅将 MinerU 实际解析并完成入库的 PDF 计入成功数。文档版面预览与网络探测不代替解析验收。");
}
function audit(){
 const stats=meta.resources;
 const profiles={host:"Rust 宿主",worker:"子进程合计",embedding:"向量与重排",vectors:"Qdrant",generator:"生成模型",capture:"本地请求记录",judge:"独立评审",evaluator:"评分脚本",bridgeGen:"生成通道",bridgeJudge:"评审通道"};
 const perf=meta.studies.filter(s=>s.label.startsWith("repeat")&&s.split==="all");
 $("resource").innerHTML=(perf.length?table(["路径","组","成功 / 执行","检索 P50","端到端 P50","P95","最差"],perf.map(s=>[
  safe(s.label+" · "+s.path),item(s.group),`${s.successes} / ${s.count}`,time(s.fields.retrievalMs?.p50),time(s.fields.elapsedMs?.p50),time(s.fields.elapsedMs?.p95),time(s.fields.elapsedMs?.max)])):note("尚无完整重复样本。"))+
 table(["进程","样本数","CPU 峰值","线程峰值","文件描述符峰值","驻留峰值 MiB","私有峰值 MiB"],Object.entries(stats).map(([name,s])=>[safe(profiles[name]||name),s.samples,number(s.cpu)+"%",s.threads,s.fds,s.rss,s.private]))+
 note("每 5 秒从 WSL 的 /proc 采样。CPU 以单个逻辑核心为 100%，短任务可能落在采样间隙。驻留与私有页数统计仅覆盖在场的测试进程。不能代替 Windows 原生工作集、私有提交量及托盘休眠实测。");
 if(Object.keys(meta.native||{}).length){
   $("resource").innerHTML+='<h3 style="margin-top:20px">本机 Windows 推理进程</h3>'+
    table(["推理端","进程数","样本数","CPU 峰值","句柄峰值","工作集峰值 MiB","私有提交峰值 MiB"],Object.entries(meta.native).map(([kind,s])=>[
      kind==="gen"?"生成模型":"独立评审",s.processes,s.samples,Number.isFinite(s.peakCpu)?number(s.peakCpu)+"%":"—",s.handles,s.workingSet,s.privateCommit]))+
    note("每 5 秒采集一次模型服务器，包含启动预热。CPU 以单个逻辑核心为 100%。工作集包含共享页，不代表独占内存、显存或桌面宿主开销。");
 }
 if(meta.throughput?.length){
   $("resource").innerHTML=`<h3>实际问答吞吐</h3>`+
    table(["测试语料","并发","已执行","有效输出","时限内有效","超出原时限","终止超时","经过时间","每分钟完成","每分钟有效"],meta.throughput.map(s=>[
      safe(modes[s.phase]),s.slots,s.observed,s.valid,s.onTime,s.overReference,s.timeouts,time(s.wallMs),number(s.perMinute,2),number(s.validPerMinute,2)]))+
    note("各档从首次分派计至最后完成，仍在运行时计至快照更新时间。原 360 秒时限单独核算。20 路压力测试继续观察至 1,800 秒，晚到结果保留质量评分，时限内通过率另列。问答与评审分别运行。不同档位的题目、工具次数、输出长度和冷启动不同，不能作为同题因果比较。")+
    (meta.probes?.length?`<details><summary>本机并发测速</summary>${table(["负载","模型","并发","平均输入 Token","成功 / 计划","用时","请求 / 分","中位耗时","实际预填充 Token","输出 Token"],meta.probes.map(p=>[
      safe(p.scenario || "—"),safe(p.model),p.width,p.averageInput??"—",p.valid+" / "+p.planned,time(1000*p.seconds),number(p.requestsPerMinute,2),time(p.medianMs),
      add(p.samples.map(s=>s.processed||0)),add(p.samples.map(s=>s.generated||0))]))}
      ${note("合成请求用于选择并发档位，排除预热，不参与评分。预填充量受提示缓存影响。只比较输入和输出工作量近似的记录。")}</details>`:"")+
    $("resource").innerHTML;
 }
 const tests=meta.tests;
 const checks=tests.checks||[];
 const [before,after]=meta.performance;
 $("checks").innerHTML=table(["检查范围","状态","记录","证据位置"],checks.map(v=>[
   safe(v.name),label(v.state,v.state==="通过"?"ok":v.state==="失败"?"bad":"warn"),safe(v.note),safe(v.proof)]),[2,3])+
 `<h3 style="margin-top:20px">无窗浏览器 · 普通对话页面</h3>`+
 table(["版本","首次挂载","后三次热恢复","中位数","最慢"],[before,after].map((p,i)=>[
   i?"接入后":"接入前",time(p?.firstMs),p?p.warmMs.map(time).join(" / "):"—",time(p?.medianMs),time(p?.worstMs)]))+
 note("同一 WSL 环境、Chromium、模拟 IPC 与页面负载。原生 Windows 前台时延、托盘释放与重建、前后台授权连续性另列未验证。")+
 `<details><summary class="note">查看权限、临时侧聊与工具协议的原始回执</summary>${raw({boundaries:meta.boundaries,protocolFixture:meta.fixture})}</details>`;
 const reviewed=runs.filter(r=>r.audit);
 if(reviewed.length){
   $("checks").innerHTML+="<h3>AI 定向复核</h3>"+
     note("选取判分分歧、漏答及可疑引文，对照相应回答、编号及实际入模原文。下表汇集报告所含阶段的抽查，不代表总体错误率，不计作用户反馈。原始规则和裁判分不回写，确认的错引或无据断言单列为验收失败。")+
     table(["阶段","问答","原规则","核对结果","核验说明"],reviewed.map(r=>[
       safe(modes[r.phase]),`<button type="button" class="link" data-id="${safe(r.id)}">${safe(r.q+" · "+r.g)}</button>`,
       r.m.strictPass?"通过":"未通过",label(r.audit.finding,r.m.confirmedFault?"bad":"warn"),safe(r.audit.reason)]),[4]);
 }
 for(const repeat of meta.repeats||[]){
    const success=count(repeat.records,r=>r.success===1);
    $("checks").innerHTML+="<h3>"+safe(modes[repeat.phase])+" · 失败复测</h3>"+
      note("复测 "+repeat.records.length+" 个原始失败，重新取得输出 "+success+" 个。首轮失败仍计在原来的分母与失败原因中。")+
      table(["原题与组","首次原因","复测状态","入模召回","忠实度","模型请求","耗时","复测输出","输入 / 输出 Token","复测异常"],repeat.records.map(r=>[
        safe(r.id),safe(r.reason),safe(r.code||r.status),pct(r.recall),pct(r.faithfulness),r.requests,time(r.elapsedMs),safe(r.output)||"—",
        (r.billedInput??"—")+" / "+(r.billedOutput??"—"),safe([...r.flags,...r.protocol,...(r.overReference?["超出原时限"]:[])].join(" · "))||"—"
      ]),[1,7,9]);
 }
 if(tests.previousProtocol?.records?.length){
   const latest=new Map(runs.map(r=>[r.id,r]));
   const cpu=new Map((tests.cpuDiagnostic?.records||[]).map(r=>[r.id,r]));
   $("checks").innerHTML+='<h3 style="margin-top:20px">首次运行中发现的重复请求</h3>'+note(safe(tests.previousProtocol.summary))+
   table(["题号","方案","状态","原请求","复测请求","原重复","复测重复","原耗时","复测耗时"],tests.previousProtocol.records.map(old=>{
     const row=latest.get(old.id);
     const newRequests=row?.wire?.requestHashes;
     const fixed=cpu.get(old.id);
     return [safe(old.q),item(old.g),safe(old.status),old.requests,fixed?.requests??newRequests?.length??"—",old.same,
       fixed?.same??(newRequests?newRequests.length-new Set(newRequests).size:"—"),time(old.ms),time(fixed?.ms??row?.m.elapsedMs)];
   }))+note("重复按同一次问答内正文哈希完全相同的额外 HTTP 请求计算。原始数据保存在 evidence/runs/protocol-v1。修复前后使用相同的 WSL CPU 环境。筛选区支持排除所有先期诊断涉及的留出题。");
   if(cpu.size){
     const readRows=[...cpu.values()].filter(x=>x.modelReads>0);
     if(readRows.length)$("checks").innerHTML+='<h3 style="margin-top:20px">CPU 诊断中的文件读取提议</h3>'+
       table(["题号","组","状态","同文重复","提议读取","宿主回执","读取完成","读取失败"],readRows.map(r=>[
         safe(r.q),item(r.g),safe(r.status),r.sameBody,r.modelReads,r.readReceipts,r.completedReads,r.failedReads]))+
       note("即使模型请求内容每次不同，也可能在尝试相同工具。提议数不代表成功读取了文件。");
     $("checks").innerHTML+='<h3 style="margin-top:20px">本机推理环境与同题记录</h3>'+note(safe(tests.cpuDiagnostic.summary))+
       table(["方案","可配对","CPU 中位数","显卡中位数","CPU 请求","显卡请求","CPU 重复","显卡重复"],[..."BCD"].map(g=>{
        const pairs=[...cpu.values()].filter(old=>old.g===g).map(old=>[old,latest.get(old.id)])
         .filter(([old,r])=>Number.isFinite(old.ms)&&Number.isFinite(r?.m.elapsedMs)&&r?.wire?.requestHashes);
        if(!pairs.length)return [item(g),0,..."——————"];
        return [item(g),pairs.length,time(median(pairs.map(([o])=>o.ms))),time(median(pairs.map(([,r])=>r.m.elapsedMs))),
         add(pairs.map(([o])=>o.requests)),add(pairs.map(([,r])=>r.wire.requestHashes.length)),
         add(pairs.map(([o])=>o.same)),add(pairs.map(([,r])=>r.wire.requestHashes.length-new Set(r.wire.requestHashes).size))];
       }))+note("配对记录仅取非 PDF 阶段同题同组。先期诊断保存在 evidence/runs/cpu-diagnostic，不重复计入方案质量或样本量。");
   }
 }
 const studies=meta.studies.filter(s=>s.split==="dev"&&s.path==="retrieval"&&["explore","floor0","noDedup","lexical","rawRank","repeat"].includes(s.label));
 const alias={explore:"初始配置",floor0:"重排下限 0",noDedup:"不去重",lexical:"向量权重 0.35",rawRank:"重排无下限",repeat:"3 题 × 5 轮"};
 const hash=meta.sourceSHA;
 $("protocol").innerHTML=`<h3>方案与数据</h3>
 <p class="pre">A 不选知识库。B 只用向量。C 将 0.7 向量得分与 0.3 词项得分融合。D 在 C 基础上重排候选并启用本地模型的 0 分下限。E 直接提供题库标注的原文，模型看不到标准答案。B、C、D 各组候选数 10、入模上限 3，按原文去重。D 组不足三条时保留实际返回数。两轮比较只在相同语料、相同问题范围内进行。</p>
 <p class="pre">输入为 100 份原创合成文档，按来源家族隔离开发集 40 题与留出集 80 题。首轮排除 8 道依赖 PDF 的问题。每题冻结允许库、答案、要点、禁答项、分级证据和原文锚点。选库与原文查询、向量写入、Agent 调用、消息保存和引用回看都在隔离数据库执行。</p>
 <h3>开发集配置比较</h3>`+
 table(["设置","组","执行","入模召回","实际精度","误召回","检索 P50"],studies.map(r=>[safe(alias[r.label]),item(r.group),r.count,pct(r.fields["recall@sent"]?.mean),pct(r.fields["returnedPrecision@sent"]?.mean),pct(r.fields.falseRetrieval?.mean),time(r.fields.elapsedMs?.p50)]))+
 `<h3 style="margin-top:18px">如何读分数</h3>
 <p class="pre">检索按正确文档与原文匹配。替代证据归为一组，只记一次。Recall@k 按必需证据组覆盖计算，Precision@k 以 k 为分母，实际精度以返回数为分母。MRR 是首个相关结果的倒数排名均值，nDCG 使用分级相关度的指数增益。无答案题不参与有正例的检索均值。</p>
 <p class="pre">端到端通过要求可用输出、指定范围和参数生效、完成题目要求、匹配禁答规则、编号有效且覆盖必需证据。没有提供证据的 A 组不要求引文。单纯追问无需虚构证据。规则匹配不能替代语义判断，否定句、旧值对比与同义改写可能误判。交付时用户满意度${meta.feedback.length?`已采集 ${meta.feedback.length} 项`:"未采集（0 条人工反馈）"}。</p>
 <p class="pre">裁判读取问题、去除引文编号的回答短语及入模原文，不接收方案标记和标准答案。裁判将短语合并或识别为独立事实，并指定支持段落。短答省略版本时，若题目只限定一个版本，则复核该版本是否出现在支持段落中。上下文和回答相关性采用 0 至 2 分再归一化。声明忠实度按有原文支持的声明占比计算，裁判摘录须能在片段中定位。简洁性按无关或重复声明占比的补数计。BLEU-4 和 ROUGE-L F1 使用 NFKC 归一化后的逐字符序列，仅供参考。报告纳入的正式阶段共记录 ${meta.judgeAttempts} 次评审调用、${meta.judgeFailures} 次异常，含重试，不含开发预试验。未计分条目不填零。</p>
 <p class="pre">耗时样本从小到大排序，P95 取上取整的第 95 百分位。交互式追问保留原问题，自动终止等待，不代替用户回答。流程测试替身不混入真实模型分数。</p>
 <details><summary>评审提示、环境与复现索引</summary>${raw({judge:meta.protocol,experiments:meta.experiments,models:tests.models,revision:tests.revision,checks:tests.commands})}</details>`+
 note(meta.interim?"这是单文件阶段快照。完整导出随最终报告交付。":"报告内嵌了所有题目、片段和评分详情。同目录的 scores.jsonl、answers.csv、documents.jsonl、experiment.json 分别保存逐题数据、对照表、文件清单与实验设置。")+
 `<p class="note" style="overflow-wrap:anywhere">来源冻结摘要 ${safe(hash||"未记录")}</p>`;
}
function exportRows(){
 const head=["实验","编号","组","题集","问题","回答","输出状态","规则通过","复核结论","扣除已知错误后","入模召回","要点覆盖","声明忠实度","端到端毫秒","待复核项","人工满意度（1 至 5）"];
 const data=current.map(r=>[r.phase,r.q,r.g,refers(r).split,refers(r).question,r.answer,r.status,r.m.strictPass,r.audit?.finding,r.m.afterAudit,r.m["recall@sent"],r.m.points,r.m.faithfulness,r.m.wallElapsedMs,r.flags.join("、"),ratings.get(r.id)]);
 const csv=[head,...data].map(row=>row.map(v=>{
   let t=String(v??"");
   if(/^[\s]*[=+\-@]/.test(t))t="'"+t;
   return '"'+t.replace(/"/g,'""')+'"';
 }).join(",")).join("\r\n");
 const a=document.createElement("a");a.download="RAG-"+$("phase").value+"-"+$("split").value+".csv";
 const url=URL.createObjectURL(new Blob(["\uFEFF",csv],{type:"text/csv;charset=utf-8"}));
 a.href=url;a.click();setTimeout(()=>URL.revokeObjectURL(url),500);
}
const mouse=window.matchMedia("(prefers-color-scheme: dark)");
function theme(){document.documentElement.dataset.theme=$("theme").value==="auto"?(mouse.matches?"dark":"light"):$("theme").value}
$("theme").onchange=theme;mouse.addEventListener("change",theme);
$("save").onclick=exportRows;
$("dismiss").onclick=()=>$("viewer").close();
$("viewer").addEventListener("close",()=>{lastViewed=null;$("details").replaceChildren()});
$("phase").onchange=$("split").onchange=refresh;
$("curve").onchange=()=>drawCurve(current);
$("search").oninput=refresh;
for(const [id] of choices)$(id).onchange=refresh;
$("reset").onclick=()=>{for(const [id] of choices)$(id).value="";$("search").value="";refresh()};
document.addEventListener("click",event=>{
 const target=event.target.closest("button");
 if(!target){
  const button=event.target.closest("#questions tr")?.querySelector("button[data-id]");
  if(button)button.click();
  return;
 }
 const d=target.dataset;
 if(d.page){page+=Number(d.page);questionTable();return}
 if(d.issue){$("issue").value=d.issue;refresh();$("cases").scrollIntoView();return}
 if(d.id){inspectQuestion(d.id);return}
 if(d.doc){showDocument(d.doc,[Number(d.left),Number(d.right)]);return}
 if(d.jump&&$(d.jump)){$(d.jump).open=true;$(d.jump).scrollIntoView({block:"center"})}
});
const links=Array.from(document.querySelectorAll("nav a"));
function active(){
 const visible=links.filter(a=>$(a.hash.slice(1)).getBoundingClientRect().top<=150);
 const select=visible.at(-1)||links[0];
 for(const a of links)a.classList.toggle("active",a===select);
}
window.addEventListener("scroll",active,{passive:true});
theme();inventory();audit();refresh();active();
