"use strict";
const $ = id => document.getElementById(id);
const {stages, runs, cases, texts, extraCases, revision, supplement, history: previousReport} = JSON.parse($("evidence").textContent);
const safe = value => String(value ?? "").replace(/[&<>"']/g,c=>({"&":"&amp;","<":"&lt;",">":"&gt;",'"':"&quot;","'":"&#39;"}[c]));
const number = (v,d=1) => Number.isFinite(v)?v.toLocaleString("zh-CN",{maximumFractionDigits:d}):"—";
const pct = value => Number.isFinite(value)?number(value*100)+"%":"—";
const time = v => !Number.isFinite(v)?"—":v<1000?number(v,1)+" ms":number(v/1000,2)+" s";
const avg = a => a.length?a.reduce((a,b)=>a+b,0)/a.length:null;
const quantile = (a,q) => {
  if (!a.length) return null;
  const s = [...a].sort((a,b)=>a-b);
  if(q===.5 && s.length%2===0) return avg([s[s.length/2 - 1],s[s.length/2]]);
  return s[Math.ceil(s.length*q)-1];
};
const unique = a => [...new Set(a)];
const kinds = {single:"单点事实",paraphrase:"同义改写",multi:"多处证据",table:"表格与代码",
  version:"版本冲突",noise:"长文与噪声",clarify:"歧义澄清",unanswerable:"无答案"};
const paths = {chat:"普通聊天",retrieval:"独立检索",agent:"桌面 Agent"};
const outcomes = {win:"改善",loss:"退化",same:"持平",missing:"缺测"};
const stageIds = stages.map(s=>s.id);
const name = id => id.toUpperCase()+" "+stages.find(s=>s.id===id).title;
const selected = () => $("phase").value;
const previous = () => "s"+(Number(selected().slice(1))-1);
const options = labels => Object.entries(labels).map(([id,text])=>'<option value="'+safe(id)+'">'+safe(text)+'</option>').join("");
const empty = text => '<p class="empty">'+safe(text || "没有符合当前条件的记录")+'</p>';
const note = text => '<p class="note">'+text+'</p>';
const label = (s,c="") => '<span class="pill '+c+'">'+safe(s)+'</span>';
const meter = (v,color) => '<span class="track"><i style="--c:'+color+';width:'+Math.max(0,Math.min(100,v*100))+'%"></i></span>';
const spot = (title,value,description) => '<div class="stat"><div>'+title+'</div><strong>'+value+'</strong><small>'+description+'</small></div>';
const small = text => '<small class="n">'+text+'</small>';
const stageButton = id => '<button type="button" class="link" data-stage="'+id+'">'+name(id)+'</button>';
function table(headers,body,wrap=[],highlight=false) {
  if (!body.length) return empty();
  const head = headers.map(h=>'<th scope="col">'+h+'</th>').join("");
  const rows = body.map((row,i)=>{
    const css = highlight && stageIds[i]===selected()?' class="selected"':"";
    return '<tr'+css+'>'+row.map((value,j)=>'<td'+(wrap.includes(j)?' class="wraptext"':'')+'>'+(value??"—")+'</td>').join("")+'</tr>';
  }).join("");
  return '<div class="scroller"><table><thead><tr>'+head+'</tr></thead><tbody>'+rows+'</tbody></table></div>';
}

const metrics = {
  success:["执行成功","rate"], endToEnd:["端到端通过","rate"], ruleCorrect:["内容通过","rate"],
  unexpectedQuestion:["多余追问","rate",-1], interactiveQuestion:["交互式追问","rate",0],
  abstain:["正确拒答","rate"], clarify:["正确澄清","rate"], points:["要点覆盖","percent"],
  citationCoverage:["引用覆盖","percent"], validCitations:["编号有效","percent"],
  citedRelevant:["引用相关","percent"], exactMatch:["完全一致","rate"], bleu:["BLEU","decimal"],
  rougeL:["ROUGE-L","decimal"], falseRetrieval:["无答案仍送入","rate",-1],
  actualK:["实际条数","number",0], requests:["模型请求","number",0],
  wireIn:["请求输入 Token","number",-1],wireOut:["请求输出 Token","number",0],
  inputTokens:["输入 Token","number",-1],outputTokens:["输出 Token","number",0],
  retrievalMs:["检索 P50","time",-1], embeddingMs:["向量化 P50","time",-1],
  searchMs:["搜索 P50","time",-1], rerankMs:["重排 P50","time",-1], firstMs:["首字 P50","time",-1],
  elapsedMs:["总耗时 P50","time",-1], p95:["总耗时 P95","time",-1], maximum:["最慢","time",-1],
};
for(const k of [1,3,5,10,"sent"]){
  for(const [key,label,unit] of [["completeEvidence","证据齐全","rate"],["recall","召回","percent"],
      ["precision","固定精度","percent"],["returnedPrecision","实际精度","percent"],
      ["rr","MRR","decimal"],["ndcg","nDCG","decimal"]]){
    metrics[key+"@"+k]=[k==="sent"?"入模"+label:label+"@"+k,unit];
  }
}

const sourceKey=key=>["p95","maximum"].includes(key)?"elapsedMs":key;
function stat(rows,key){
  const [,unit]=metrics[key];
  const actual=sourceKey(key);
  const values=rows.map(r=>r.m[actual]).filter(Number.isFinite);
  const n=values.length;
  if(!n) return {value:null, text:"—", n:0, count:""};
  const value=unit==="time"?quantile(values,key==="p95"?.95:key==="maximum"?1:.5):avg(values);
  const count=unit==="rate"?values.reduce((a,b)=>a+b,0)+" / "+n:"n="+n;
  const text=unit==="time"?time(value):unit==="rate"||unit==="percent"?pct(value):number(value,unit==="decimal"?4:2);
  return {value,text,n,count};
}
function valueCell(rows,key){
  const {text,count}=stat(rows,key);
  return text+(count?small(count):"");
}
const byStage=(id,path)=>current.filter(r=>r.stage===id&&r.path===path);
function pairedRows(path,reference){
  const a=byStage(reference,path),b=byStage(selected(),path);
  const left=new Map(a.map(r=>[r.q,r])),right=new Map(b.map(r=>[r.q,r]));
  return unique([...left.keys(),...right.keys()]).sort().map(q=>{
    const before=left.get(q),after=right.get(q);
    const diff=before&&after?Number(passed(after))-Number(passed(before)):null;
    return {q,path,before,after,verdict:diff===null?"missing":diff>0?"win":diff<0?"loss":"same"};
  });
}
function passed(r){
  if(!r.m.success) return false;
  if(r.path!=="retrieval") return r.m.endToEnd===1;
  return cases[r.q].evidence.length?r.m["completeEvidence@sent"]===1:r.m.falseRetrieval===0;
}
function delta(path,key,reference){
  if(selected()===reference || !stageIds.includes(reference)) return "—";
  const a=byStage(reference,path),b=byStage(selected(),path);
  const first=stat(a,key),second=stat(b,key);
  if(!first.n||!second.n) return "—";
  const keys=rows=>rows.filter(r=>Number.isFinite(r.m[sourceKey(key)])).map(r=>r.q).sort().join("|");
  if(first.n!==second.n || keys(a)!==keys(b)) return '<span class="faint">样本不同</span>';
  const [,unit,direction=1]=metrics[key];
  const change=second.value-first.value;
  const percent=unit==="rate"||unit==="percent";
  const digits=unit==="decimal"?4:percent?2:1;
  const value=Number((change*(percent?100:1)).toFixed(digits));
  const tone=value*direction>0?"ok":value*direction<0?"bad":"faint";
  const suffix=percent?" 个百分点":unit==="time"?" ms":"";
  return '<span class="'+tone+'">'+(value>0?"+":"")+number(value,digits)+suffix+'</span>';
}
function headlineCard(path,key){
  const title=path==="chat"&&key==="elapsedMs"?"普通聊天耗时 P50":metrics[key][0];
  const {text,count}=stat(byStage(selected(),path),key);
  return spot(title,text+(count?small(count):""),"较 S0 "+delta(path,key,"s0")+"<br>较上阶段 "+delta(path,key,previous()));
}
function bars(target,path,key){
  const rows=stageIds.map(id=>stat(byStage(id,path),key));
  const max=["rate","percent"].includes(metrics[key][1])?1:Math.max(...rows.map(r=>r.value),1);
  $(target).innerHTML=rows.every(row=>!row.n)?empty("该指标在当前样本中无定义"):rows.map((r,i)=>{
    const active=stageIds[i]===selected(),tone=active?"var(--primary)":"color-mix(in srgb,var(--info) 54%,var(--muted))";
    return '<div class="'+(active?"selected":"")+'">'+stageButton(stageIds[i])+meter(r.value/max,tone)+'<strong title="'+r.count+'">'+r.text+'</strong></div>';
  }).join("");
}
function series(path,title,keys){
  const rows=stageIds.map(id=>[stageButton(id),...keys.map(k=>valueCell(byStage(id,path),k))]);
  return '<h3>'+title+'</h3>'+table(["阶段",...keys.map(k=>metrics[k][0])],rows,[],true);
}
function pairSummary(path,id){
  const pairs=pairedRows(path,id);
  const n=v=>pairs.filter(p=>p.verdict===v).length;
  return '<div class="inline"><strong>'+paths[path]+' · 对比 '+id.toUpperCase()+'</strong>'+
    label("改善 "+n("win"),"ok")+label("退化 "+n("loss"),"bad")+label("持平 "+n("same"),"faint")+
    (n("missing")?label("缺测 "+n("missing"),"warn"):"")+
    '<button class="link" data-path="'+path+'" data-ref="'+id+'">核对同题</button></div>';
}
let current=[],visible=[],page=0;
const perPage=14;
const curveKeys=["completeEvidence@sent","recall@sent","returnedPrecision@sent","ndcg@3","rr@10","actualK","falseRetrieval","retrievalMs"];
const chatKeys=["endToEnd","ruleCorrect","unexpectedQuestion","points","citationCoverage","firstMs","elapsedMs","wireIn","requests"];
const selectKeys=keys=>options(Object.fromEntries(keys.map(k=>[k,metrics[k][0]])));

function comparison(path){
  const references=unique(["s0",previous()]).filter(id=>id!==selected()&&stageIds.includes(id));
  if(!references.length) return "";
  const shared=["success","actualK","retrievalMs","elapsedMs","p95","maximum"];
  const routeKeys=path==="retrieval"?
    ["falseRetrieval","embeddingMs","searchMs","rerankMs",...Object.keys(metrics).filter(k=>k.includes("@"))]:
    ["endToEnd","ruleCorrect","points","abstain","clarify","unexpectedQuestion","interactiveQuestion","citationCoverage","validCitations","citedRelevant",
      "exactMatch","bleu","rougeL","firstMs","wireIn","wireOut","inputTokens","outputTokens","requests"];
  const body=[...shared,...routeKeys].map(key=>[metrics[key][0],
    valueCell(byStage(selected(),path),key),
    ...references.flatMap(id=>[valueCell(byStage(id,path),key),delta(path,key,id)])]);
  const head=["指标",name(selected()),...references.flatMap(id=>[name(id),"相对 "+id.toUpperCase()])];
  return '<details class="panel"><summary>'+paths[path]+' · 展开 '+selected().toUpperCase()+' 的全部指标差值</summary>'+
    note("差值为当前值减去对照值。绿色和红色分别表示观察方向较好或较差，无统计显著性含义。实际条数、模型请求和输出长度无固定优劣方向。")+
    table(head,body)+'</details>';
}
function overview(){
  const base=byStage(selected(),"retrieval"),chat=byStage(selected(),"chat");
  const count=rows=>rows.filter(r=>r.m.success).length+" / "+rows.length;
  const s=stages.find(s=>s.id===selected());
  $("headline").textContent=!current.length?"该实验没有符合筛选条件的记录。请切换题集或题型。":name(selected())+"　检索完成 "+count(base)+
    (chat.length?"，普通聊天有效输出 "+count(chat):"。本组未安排普通聊天")+"。"+s.note;
  $("cards").innerHTML=headlineCard("retrieval","completeEvidence@sent")+
      headlineCard("retrieval","returnedPrecision@sent")+
      (chat.length?headlineCard("chat","endToEnd"):headlineCard("retrieval","falseRetrieval"))+
      (chat.length?headlineCard("chat","elapsedMs"):headlineCard("retrieval","retrievalMs"));
  const compare=unique(["s0",previous()]).filter(id=>id!==selected()&&stageIds.includes(id));
  const hasChat=current.some(r=>r.path==="chat");
  const paths=hasChat?["chat","retrieval"]:["retrieval"];
  $("paired").innerHTML=!current.length?empty():compare.length?
     '<div class="pairs">'+paths.map(path=>'<div>'+compare.map(id=>pairSummary(path,id)).join("")+'</div>').join("")+'</div>'+
     note("同题改善与退化按是否通过计算。检索要求送入全部必需证据组，无答案题要求没有送入片段。问答按端到端规则判定。"):
     "当前为首个可用阶段，暂时没有上阶段可比较。";
  $("right-title").textContent=hasChat?"普通聊天":"候选与耗时";
  const right=$("other").value;
  $("other").innerHTML=selectKeys(hasChat?chatKeys:["ndcg@3","actualK","retrievalMs","searchMs","rerankMs"]);
  if ([...$("other").options].some(o=>o.value===right)) $("other").value=right;
  bars("chart","retrieval",$("curve").value);
  bars("trend",hasChat?"chat":"retrieval",$("other").value);

  let html='<article class="panel">'+series("retrieval","独立检索 · 候选排序",["success","completeEvidence@1","completeEvidence@3","recall@3","recall@10","ndcg@3","rr@10"])+
     series("retrieval","实际送入的证据",["completeEvidence@sent","recall@sent","returnedPrecision@sent","precision@sent","actualK","falseRetrieval"])+
     note("固定精度的分母为配置生效后的 Top K，实际精度按每题真正送入的条数计算。没有送入时，实际精度无定义。“无答案仍送入”越低越好，召回片段不代表回答错误。")+
     '<details class="panel"><summary>展开各个 K 值的候选指标</summary>'+
     [1,3,5,10].map(k=>series("retrieval","K = "+k,["recall","precision","returnedPrecision","completeEvidence","rr","ndcg"].map(m=>m+"@"+k))).join("")+
     '</details></article>';
  if(hasChat) html+='<article class="panel">'+
     series("chat","普通聊天 · 回答与引用",["success","endToEnd","ruleCorrect","abstain","clarify","unexpectedQuestion","points","citationCoverage","validCitations","citedRelevant"])+
     note("内容通过检验要点、禁答项、拒答或澄清行为。端到端另检查编号与引用覆盖，执行失败按未通过计。“多余追问”按应回答或拒答、且成功获得输出的题目中触发交互式追问的比例计算。没有引用时不计算编号有效率。")+
     '<details class="panel"><summary>展开回答文本与参考答案的相似度</summary>'+
     series("chat","字面匹配",["exactMatch","bleu","rougeL"])+'</details></article>';
  $("quality-tables").innerHTML=paths.map(comparison).join("")+html;
  $("latency").innerHTML=series("retrieval","独立检索",["embeddingMs","searchMs","rerankMs","retrievalMs","elapsedMs","p95","maximum"])+
    (hasChat?series("chat","普通聊天 · 每题耗时、平均用量与请求数",["firstMs","elapsedMs","p95","maximum","wireIn","wireOut","inputTokens","outputTokens","requests"]):"")+
    note("耗时来自实际记录，包含有耗时的失败请求。P50 取中位数，P95 取向上取整的第 95 百分位。仅触发交互式追问的回合可能没有正文首字。请求用量合计本题所有本地模型回执，含复核、追问和报错前的生成。其余用量来自宿主，缺失时不按 0 计算。");
  const details=unique(current.map(r=>cases[r.q].kind)).map(kind=>{
    const byKind=path=>byStage(selected(),path).filter(r=>cases[r.q].kind===kind);
    const retrieval=byKind("retrieval"),answers=byKind("chat");
    return ['<button type="button" class="link" data-kind="'+safe(kind)+'">'+safe(kinds[kind]||kind)+'</button>',
      retrieval.length,valueCell(retrieval,"completeEvidence@sent"),valueCell(retrieval,"falseRetrieval"),
      valueCell(retrieval,"returnedPrecision@sent"),valueCell(retrieval,"actualK"),
      ...(hasChat?[valueCell(answers,"success"),valueCell(answers,"endToEnd"),valueCell(answers,"citationCoverage")]:[])];
  });
  $("breakdown").innerHTML='<h3>'+name(selected())+' · 各题型表现</h3>'+
    table(["题型","检索题数","入模证据齐全","无答案仍送入","实际精度","实际条数",...(hasChat?["有效输出","端到端通过","引用覆盖"]:[])],details);
}
function protocol(){
  $("review").hidden=!(stageIds.includes("s6") && runs.filter(r=>r.stage==="s6"&&r.path==="chat"&&!r.m.endToEnd).map(r=>r.q).sort().join(",")==="Q004,Q034,Q047");
  const names={A:"无库",B:"纯向量",C:"混合",D:"混合与重排",E:"标准原文"};
  const historical=previousReport[$("split").value];
  $("baseline").hidden=!historical;
  document.querySelector('nav [href="#baseline"]').hidden=!historical;
  if(historical){
    $("history").innerHTML=table(["历史组","计划","有效输出","严格通过","扣除已核实问题后"],Object.entries(historical).map(([key,row])=>[
      key+"　"+names[key],row.n,...["success","strictPass","afterAudit"].map(k=>row[k]+" / "+row.n)
    ]))+note("历史问答的扣分来自定向抽查，未经复核的答案仍可能有误。");
  }
  $("supplement").hidden=!extraCases.length;
  $("supplement").innerHTML="<h3>新题 · 两个库、8 份文档、103 个块</h3>"+
    note("每题 5 轮，展示通过次数和检索耗时中位数。自动核对入选片段包含全部要求词且没有禁用词。重复测量用于观察抖动，题目独立于主表和筛选。")+
    table(["问题",...stageIds.map(id=>id.toUpperCase())],extraCases.map(c=>[safe(c.question),...stages.map(s=>{
      const results=(s.extra||[]).filter(r=>r.id===c.questionId);
      return results.length ? results.filter(r=>r.passed).length+" / "+results.length+
        small(time(quantile(results.map(r=>r.ms).filter(Number.isFinite),.5))) : null;
    })]),[0]);
  $("update").hidden=!revision;
  if(revision){
    const phases={initial:"首次入库",same:"相同内容",edited:"修改一段",rollback:"过期与失败",tags:"只改标签"};
    $("update").innerHTML="<h3>版本更新 · 本地主机与嵌入请求交叉核对</h3>"+
      table(["操作","实际嵌入块数","耗时"],revision.checks.filter(r=>phases[r.phase]).map(r=>[
        phases[r.phase],revision.actualEmbeddingInputs[r.phase],time(r.endMs-r.startMs)]))+
      note("同一文档更新时复用 "+revision.reused+" 块。过期写入与非法编码均被拒绝，已发布版本可读，旧引用失效，新内容可检索，删除后不可读。");
  }
  const {parent,focus,scale}=supplement;
  $("windows").hidden=!parent;
  if(parent) $("windows").innerHTML="<h3>同一出处 · 父块和子块</h3>"+
    note("独立库将父块设为 1024、子块设为 128。问题是备用探头 SKY-442 的校验间隔。两次检索定位到相同文档与版本，原文区间以 UTF-16 计。")+
    table(["设置","起点","终点","长度","原文"],parent.map((r,i)=>[i?"相邻数为 0":"相邻数留空",r.startOffset,r.endOffset,r.endOffset-r.startOffset,
      '<details><summary>展开原文</summary><p class="pre">'+safe(r.text)+'</p></details>']),[4]);
  $("focused").hidden=!focus;
  if(focus) $("focused").innerHTML="<h3>多问补查 · 实际嵌入次数</h3>"+
    table(["设置","问题","嵌入条数","引用条数"],focus.map((r,i)=>[["关闭自适应","开启自适应","限定标签","单问"][i],safe(r.question),r.inputs,r.cited]),[1])+
    note("前两次固定 Top K 为 1，验证补查不扩大引用条数。第三次核对全部候选都来自标签匹配的文档。这里只验证是否补查和权限范围。");
  $("scale").hidden=!scale;
  if(scale) $("scale").innerHTML="<h3>候选访问 · 长文档的单次向量查询</h3>"+
    table(["模式","返回字节中位数","P50","与全量前十同序"],Object.entries(scale.summary).map(([k,v])=>[
      {full:"精确全量",top:"精确前十",auto:"引擎自行选择前十"}[k],number(v.bytes),time(v.ms),v.sameTop10+" / "+scale.rounds.length]))+
    note("真实 Qdrant 单文档 "+scale.count+" 个点，已建向量索引 "+scale.indexed+" 个点。相同向量与权限条件，预热一轮后轮换顺序。耗时不包含嵌入与重排，字节为响应正文。样本不能证明大规模 HNSW 的性能，也没有验证 IVF 或 PQ。混合检索保留全量精确分数。");
  $("resource").innerHTML=table(["阶段","采样点","窗口","宿主 CPU 秒","宿主 RSS 峰值","线程峰值","文件描述符峰值","服务 RSS 合计峰值"],
    stages.map(({id,resources:r})=>[stageButton(id),r.samples,number(r.window)+" s",number(r.hostCpu),
      r.rssKiB?number(r.rssKiB/1024)+" MiB":"—",r.threads,r.fds,r.servicePeak?number(r.servicePeak/1024)+" MiB":"—"]));
  $("fingerprints").innerHTML=stages.map(s=>'<h3>'+name(s.id)+'</h3><p class="pre">'+safe(s.note)+'</p>'+
    '<p>scores.jsonl　<code>'+safe(s.digest)+'</code></p><pre>'+safe(JSON.stringify(s.manifest,null,2))+'</pre>').join("");
  $("protocol").innerHTML=`
    <h3>样本与路径</h3>
    <p>本机隔离的合成语料共 92 份非 PDF 文档。主组独立检索每阶段覆盖 112 题，开发集 37 题、留出集 75 题。普通聊天从留出集每类按题号取前 3 题，共 24 题。全部库专项使用同样的 24 题。重排专项每类取第 1 题，共 8 题。专项只做检索。</p>
    <h3>模型与配置</h3>
    <p>宿主连接本地 Qdrant 与 BGE 中文嵌入模型。普通聊天使用 Qwen3 1.7B，温度 0，关闭思考，单并发。从 S3 开始显式开启自适应，每阶段累计启用新策略。主组提交混合检索、10 个候选，未显式设置 Top K。重排专项指定 Top K 为 3，使用 BGE 重排 10 个候选，分数阈值为 0。逐题窗口可核对实际参数。</p>
    <h3>分母与证据</h3>
    <p>每阶段的执行成功率与端到端通过率按计划计算。其余指标按有定义的记录取均值，空分母显示短横线。召回要求正确文档内命中归一化后的标注原句，同一组证据只算一次。候选排序用首次检索结果，入模列按首轮实际分配编号的片段计算。引用覆盖按引用证据组占必需组的比例衡量。</p>
    <h3>如何解读差异</h3>
    <p>同题以题号、路径、实验组和轮次配对。阶段有累积修改，先看相对 S0 的总变化，再看相对上阶段的变化。仅当参与计算的题号一致时显示指标差。S0 的 Q023 原样重复问题仍被判为澄清通过，S1 的 Q001 在末句混淆了缺失字段与显式空值也被判为通过。规则分不能替代事实核查。S0 有 3 题、S3 有 4 题缺少完整模型用量，不能根据总量估算节省比例。留出题曾用于历史诊断，每题每阶段的单次生成只支持回归观察，不能证明稳定提升。</p>`;
}
function resultLabel(r){
  if(!r) return label("缺测","warn");
  if(!r.m.success) return label("执行失败","bad");
  if(r.path==="retrieval"){
    const negative=!cases[r.q].evidence.length;
    return passed(r)?label(negative?"无片段":"齐全","ok"):label(negative?"误召回":"不全","bad");
  }
  return passed(r)?label("通过","ok"):label("未通过","bad");
}
function inspect(r,id){
  if(!r) return '<div class="panel"><h3>'+name(id)+'</h3>'+empty("未安排或未收录此题")+'</div>';
  const details=['<h3>'+name(id)+'　'+resultLabel(r)+'</h3>',
    '<p class="faint">'+safe(r.id)+' · '+time(r.m.elapsedMs)+'</p>'];
  if(r.error||r.code||!r.m.success) details.push('<p class="bad pre">'+safe([r.code,r.error||r.status].filter(Boolean).join(" · "))+'</p>');
  if(r.path!=="retrieval"){
    const expected={answer:"直接回答",clarify:"询问具体条件",abstain:"拒答"}[cases[r.q].expectedAction];
    const actual=r.m.success?r.status==="clarification"?"交互式追问":"输出正文":"执行失败";
    details.push('<p>预期 '+safe(expected)+' · 实际 '+label(actual,r.m.unexpectedQuestion?"warn":"faint")+'</p>');
    details.push('<h4>实际回答</h4><div class="pre">'+safe(r.answer||"未收到回答")+'</div>');
    for (const q of r.questions||[]) {
      details.push('<h4>提问表单</h4><p>'+safe(q.question)+'</p>'+
        table(["原始选项","说明"],(q.options||[]).map((option,i)=>[
          safe(option.label)+(i===q.recommendedIndex?" "+label("模型推荐","faint"):""),safe(option.description)
        ]),[0,1]));
    }
    const found=r.m.keyHits||[],missed=r.m.success?cases[r.q].keyPoints.filter(point=>!found.includes(point)):[];
    for(const [title,list,className] of [["命中要点",found,"ok"],["未匹配要点",missed,"bad"],["触发禁答项",r.m.forbiddenHits,"bad"],["无效编号",r.m.invalid,"bad"]]){
      if(list?.length) details.push('<div class="pre">'+label(title,className)+" "+safe(list.join(" · "))+'</div>');
    }
    details.push('<p>引用覆盖 '+pct(r.m.citationCoverage)+' · 首字 '+time(r.m.firstMs)+'</p>');
  }
  details.push('<h4>候选与实际证据</h4><p>入模 '+number(r.m.actualK)+' 条 · 检索 '+time(r.m.retrievalMs)+' · 召回 '+pct(r.m["recall@sent"])+'</p>');
  const hits=[...r.hits].sort((a,b)=>(a.citation??Infinity)-(b.citation??Infinity));
  if(!hits.length) details.push(note("没有候选片段"));
  details.push('<div class="sources">');
  for(const h of hits){
    const n=h.citation?"[K"+h.citation+"]":"候选 "+h.rank;
    const groups=Object.keys(h.groups||{});
    details.push('<details><summary>'+safe(n+" "+(h.documentName||h.source))+" "+
      label(groups.length?"命中 "+groups.join("、"):"无标注匹配",groups.length?"ok":"faint")+
      '</summary><p class="faint">'+safe(h.location)+' · 初排 '+number(h.rank)+' · 得分 '+number(h.score,4)+
      (h.rerankRank?' · 重排 '+number(h.rerankRank)+' · 得分 '+number(h.rerankScore,4):"")+
      '</p><p class="faint">'+safe(h.source)+' · 修订 '+safe(h.version)+' · UTF-16 '+number(h.startOffset)+' 至 '+number(h.endOffset)+
      '</p><p class="pre">'+safe(texts[h.text])+'</p></details>');
  }
  details.push('</div><details><summary>检索参数与回执</summary><pre>'+safe(JSON.stringify({options:r.options,receipts:r.receipts},null,2))+'</pre></details>');
  if(r.calls.length) details.push('<details><summary>模型请求摘要 · '+r.calls.length+' 次</summary><pre>'+safe(JSON.stringify(r.calls,null,2))+'</pre></details>');
  details.push('<details><summary>原始评分</summary><pre>'+safe(JSON.stringify(r.m,null,2))+'</pre></details>');
  return '<article class="panel">'+details.join("")+'</article>';
}
function openPair(index){
  const pair=visible[index], c=cases[pair.q];
  $("dialog-title").textContent=pair.q+" · "+paths[pair.path]+" · "+(kinds[c.kind]||c.kind);
  $("details").innerHTML='<h3>'+safe(c.question)+'</h3><div class="block"><h4>参考答案</h4><div class="pre">'+safe(c.answer)+'</div>'+
    (c.evidence.length?'<details><summary>查看标注原句</summary>'+c.evidence.map(h=>'<p class="pre">'+safe(h.group+" · "+h.documentId+"　"+h.quote)+'</p>').join("")+'</details>':note("本题未标注可回答的证据"))+
    '</div><div class="two">'+inspect(pair.before,$("reference").value)+inspect(pair.after,selected())+'</div>';
  $("viewer").showModal();
  $("viewer").scrollTop=0;
}
function matches(r,query){
  return r && (r.answer.toLowerCase().includes(query)||r.hits.some(h=>(h.documentName+" "+h.source).toLowerCase().includes(query)));
}
function questionTable(){
  const reference=$("reference").value,path=$("path").value,query=$("search").value.trim().toLowerCase();
  const outcome=$("outcome").value;
  visible=path?pairedRows(path,reference).filter(pair=>{
    const {q,before,after,verdict}=pair;
    if(outcome==="failed"&&(!after||after.m.success)) return false;
    if(outcome==="miss"&&(!after||passed(after))) return false;
    if(outcome in outcomes && verdict!==outcome) return false;
    return !query||(q+" "+cases[q].question).toLowerCase().includes(query)||matches(before,query)||matches(after,query);
  }):[];
  const pages=Math.ceil(visible.length/perPage);
  page=Math.max(0,Math.min(page,pages-1));
  $("paging").innerHTML=visible.length+' 题　'+(pages?page+1:0)+' / '+pages+
    '<button data-page="-1" '+(page?"":"disabled")+'>上一页</button><button data-page="1" '+(page+1<pages?"":"disabled")+'>下一页</button>';
  const rows=visible.slice(page*perPage,(page+1)*perPage).map(({q,verdict,before,after},i)=>{
    const change=label(outcomes[verdict],verdict==="win"?"ok":verdict==="loss"?"bad":"faint");
    const c=cases[q];
    return [safe(q),safe(kinds[c.kind]||c.kind),'<button class="link" data-id="'+(page*perPage+i)+'">'+safe(c.question)+'</button>',
      resultLabel(before),resultLabel(after),change,time(before?.m.elapsedMs),time(after?.m.elapsedMs)];
  });
  $("questions").innerHTML=table(["题号","题型","问题",reference.toUpperCase(),selected().toUpperCase(),"变化","原耗时","当前耗时"],rows,[2]);
  $("save").disabled=!visible.length;
}
function refresh(){
  current=runs.filter(r=>r.group===$("group").value && ($("split").value==="all"||cases[r.q].split===$("split").value)
    && (!$("kind").value||cases[r.q].kind===$("kind").value));
  const prevPath=$("path").value;
  $("path").innerHTML=options(Object.fromEntries(Object.keys(paths).filter(p=>current.some(r=>r.path===p)).map(p=>[p,paths[p]])));
  if(current.some(r=>r.path===prevPath)) $("path").value=prevPath;
  $("reference").innerHTML=options(Object.fromEntries(stageIds.map(id=>[id,name(id)])));
  $("reference").value=stageIds[0];
  page=0;
  overview();
  protocol();
  questionTable();
}
function reset(){
  $("search").value=$("outcome").value=$("kind").value="";
  $("split").value="holdout";
  $("group").value=$("group").options[0].value;
  $("path").value="";
  refresh();
}
function download(){
  const data=visible.map(({q,before,after,verdict})=>({question:cases[q],verdict,before,after}));
  const value=JSON.stringify(data,(key,item)=>key==="hits"?item.map(h=>({...h,text:texts[h.text]})):item,2);
  const url=URL.createObjectURL(new Blob([value],{type:"application/json"}));
  const link=document.createElement("a");
  link.download="RAG-"+$("reference").value+"-"+selected()+"-"+$("path").value+".json";
  link.href=url;
  link.click();
  setTimeout(()=>URL.revokeObjectURL(url),1000);
}
function theme(){
  const mode=$("theme").value;
  document.documentElement.dataset.theme=mode==="auto"?(dark.matches?"dark":"light"):mode;
}
const dark=matchMedia("(prefers-color-scheme: dark)");
const links=Array.from(document.querySelectorAll("nav a"));
function active(){
  const candidates=links.filter(a=>!a.hidden&&$(a.hash.slice(1)).getBoundingClientRect().top<=150);
  const current=candidates.at(-1)||links[0];
  for(const a of links) a.classList.toggle("active",a===current);
}
$("made").textContent=stages.length+" 个阶段 · "+number(runs.length,0)+" 条记录";
$("env").textContent="WSL　/　Qdrant　/　BGE　/　Qwen3 1.7B";
$("group").innerHTML=options(Object.fromEntries(unique(runs.map(r=>r.group)).map(g=>[g,g])));
$("kind").innerHTML=options({"":"全部题型",...kinds});
$("phase").innerHTML=options(Object.fromEntries(stageIds.map(id=>[id,name(id)])));
$("phase").value=stageIds.at(-1);
$("curve").innerHTML=selectKeys(curveKeys);
$("curve").value="returnedPrecision@sent";
$("save").onclick=download;
$("reset").onclick=reset;
$("dismiss").onclick=()=>$("viewer").close();
$("theme").onchange=theme;
$("search").oninput=()=>{page=0;questionTable()};
for(const id of ["kind","split","phase","group"]) $(id).onchange=refresh;
for(const id of ["curve","other"]) $(id).onchange=overview;
for(const id of ["reference","path","outcome"]) $(id).onchange=()=>{page=0;questionTable()};
function actions(event){
  const target=event.target.closest("button")||event.target.closest("#questions tbody tr")?.querySelector("button");
  if(!target) return;
  const d=target.dataset;
  if(d.id!==undefined) openPair(Number(d.id));
  if(d.page){page+=Number(d.page); questionTable()}
  if(d.stage){$("phase").value=d.stage; refresh(); $("overview").scrollIntoView()}
  if(d.kind){$("kind").value=d.kind;refresh();$("cases").scrollIntoView()}
  if(d.ref){
    $("reference").value=d.ref; $("path").value=d.path; $("search").value=$("outcome").value="";
    page=0; questionTable(); $("cases").scrollIntoView();
  }
}
document.addEventListener("click",actions);
dark.addEventListener("change",theme);
window.addEventListener("scroll",active,{passive:true});
window.addEventListener("pagehide",event=>{
  if(event.persisted) return;
  document.removeEventListener("click",actions);
  dark.removeEventListener("change",theme);
  window.removeEventListener("scroll",active);
},{once:true});
theme();
refresh();
active();
