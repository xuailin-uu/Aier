const $ = selector => document.querySelector(selector);
const $$ = selector => Array.from(document.querySelectorAll(selector));
const node = (tag, text, css) => {
  const result = document.createElement(tag);
  if (text != null) result.textContent = text;
  if (css) result.className = css;
  return result;
};
const add = (parent,...nodes) => { parent.append(...nodes); return parent; };
const tone = state => state === "失败" ? "fail" : ["通过","容差内通过"].includes(state) ? "pass" : "open";
const badge = (label, state = label) => {
  const result = node("span",label,"state");
  result.dataset.tone = tone(state);
  return result;
};
const click = (label, handler) => {
  const result = node("button", label);
  result.type = "button";
  result.onclick = handler;
  return result;
};
const proof = paths => {
  const list = node("div",null,"proof");
  for (const path of paths ?? []) {
    const file=path.split("/").at(-1);
    const depth = file === "run.json" ? 3 : ["report.json","report.md","summary.json","rate.md","rate.json"].includes(file) ? 2 : 1;
    const text=path.split("/").slice(-depth).join("/");
    const item = node("a",text);
    item.href = path.split("/").map(encodeURIComponent).join("/");
    item.title = path;
    item.target = "_blank";
    item.rel = "noopener";
    list.append(item);
  }
  return list;
};
const field = (label,text) => add(node("div",null,"field"),node("b",label),node("p",text));
const theme = matchMedia("(prefers-color-scheme: dark)");
const syncTheme = () => {
  const value=$("#theme").value;
  document.documentElement.dataset.theme = value === "system" ? theme.matches ? "dark" : "light" : value;
};
$("#theme").onchange = syncTheme;
theme.addEventListener("change",syncTheme);
syncTheme();
function accent(){
  const links=$$("nav a");
  const active=links.filter(a=> $(a.hash).getBoundingClientRect().top<=120).at(-1) ?? links[0];
  for(const link of links) if(link===active) link.setAttribute("aria-current","location"); else link.removeAttribute("aria-current");
}
window.addEventListener("scroll",accent,{passive:true});
accent();
$("#version").textContent=report.build;
$("#summary").textContent=report.summary;
$("#verdict").replaceWith(badge(report.verdict));
$("#date").textContent=report.when;
$("#meta").textContent="共 "+report.files+" 份本地证据 · "+report.screens.length+" 组界面对照 · 未连接外部模型";
function note(entry,parent) {
  const out=node("article");
  out.dataset.tone=tone(entry.state);
  add(out,node("h3",entry.title),node("p",entry.text),proof(entry.proof));
  parent.append(out);
}
for (const item of report.notes) note(item,$(item.section === "resources"?"#resources":"#highlights"));
for (const item of report.issues) note(item,$("#issues"));
$("#sources").append(proof(report.sources));
const modes = ["本次实现","本地原型","改前界面","滑动对照"];
let scene = 0, mode = 0;
const selectScreen = (index) => {
  scene = index;
  const shot = report.screens[scene];
  const image = shot.urls[[2,0,1,2][mode]];
  $("#navigator").value=String(scene);
  $("#current").src=image;
  $("#current").alt=shot.title+" · "+modes[mode];
  $("#overlay").src=shot.urls[0];
  $("#overlay").alt=shot.title+" · 本地原型";
  for (const el of $$("#rail,#overlay,#slide"))el.hidden=mode!==3;
  $("#full").href=image;
  $("#sceneTitle").textContent=String(scene+1).padStart(2,"0")+" / "+report.screens.length+"　"+shot.title;
  $("#caption").textContent=(mode===3?"左侧为本地原型，右侧为本次实现。拖动分界线对照，按方向键微调。":"")+
    (report.captions?.[shot.id] || "采用隔离数据。桌面端保留原生标题栏，原型直接从工作区页签开始。");
  $$("#picker button").forEach((el,i)=>el.setAttribute("aria-pressed",String(i===scene)));
  $$("#modes button").forEach((el,i)=>el.setAttribute("aria-pressed",String(i===mode)));
};
for(const [index,shot] of report.screens.entries()){
  const pick=click(shot.title,()=>selectScreen(index));
  pick.prepend(node("span",String(index+1).padStart(2,"0")));
  $("#picker > div").append(pick);
  $("#navigator").add(new Option(shot.title,String(index)));
}
$("#navigator").onchange=e=>selectScreen(Number(e.target.value));
for (const [index,label] of modes.entries()) $("#modes").append(click(label,()=>{mode=index;selectScreen(scene);}));
$("#slide").oninput=e=>$("#scene").style.setProperty("--cursor",e.target.value+"%");
const zoom = (src,label) => {
  $("#large strong").textContent=label;
  $("#large img").src=src;
  $("#large img").alt=label;
  $("#large").showModal();
};
$("#zoom").onclick=()=>zoom($("#current").src,$("#current").alt);
for(const item of report.native){
  const box=click(item.title,()=>zoom(item.path,item.title));
  const photo=node("img");
  photo.src=item.path;
  photo.alt="";
  photo.loading="lazy";
  box.prepend(photo);
  $("#native").append(box);
}
$("#close").onclick=()=>$("#large").close();
selectScreen(0);

const detail = (id,title,status,state) => {
  const card=node("details"), header=node("summary");
  if(id)header.append(node("code",id));
  add(header,node("strong",title),badge(status,state));
  const body=node("div",null,"body");
  add(card,header,body);
  return {card,body};
};
function caseTable({title, columns, values, multiline = []}) {
  const table = node("table");
  table.setAttribute("aria-label",title);
  const cell = tag => (value,index) => node(tag,value,multiline.includes(index) ? "long-text" : undefined);
  const head = add(node("tr"), ...columns.map(cell("th")));
  const body = node("tbody");
  for (const fields of values) body.append(add(node("tr"),...fields.map(cell("td"))));
  return add(node("div",null,"grid-wrap"),add(table,add(node("thead"),head),body));
}
const rows=report.cases.map(entry=>{
  const {card,body}=detail(entry.id,entry.title,entry.state);
  card.id=entry.id;
  if(entry.setup)body.append(field("操作",entry.setup));
  if(entry.expect)body.append(field("通过条件",entry.expect));
  body.append(field("实测",entry.result));
  if(entry.gap)body.append(field("缺口与复测",entry.gap));
  if (entry.table) body.append(caseTable(entry.table));
  body.append(proof(entry.proof));
  $("#cases").append(card);
  return {card,entry,keywords:[entry.id,entry.title,entry.setup,entry.expect,entry.result,entry.gap,...(entry.table?.values.flat() ?? [])].join(" ").toLowerCase()};
});
let filter="全部";
const counts = ["通过","失败","未验证"].map(name=>[name,rows.filter(r=>r.entry.state===name).length]);
const filterCases=()=>{
  const text=$("#query").value.trim().toLowerCase();
  const exact = /^a[0-9]{2}$/.test(text);
  for (const {card,entry,keywords} of rows) {
    const matches = exact ? entry.id.toLowerCase() === text : keywords.includes(text);
    card.hidden = (filter !== "全部" && entry.state !== filter) || !matches;
  }
  const showing = rows.filter(r=>!r.card.hidden);
  $("#counter").textContent="显示 "+showing.length+" / "+rows.length+" 项";
  $("#toggle").disabled=!showing.length;
  $("#toggle").textContent=showing.every(r=>r.card.open) && showing.length ? "收起可见用例" : "展开可见用例";
  $$("#kinds button").forEach(el=>el.setAttribute("aria-pressed",String(el.dataset.name===filter)));
};
for(const [name,count] of [["全部",rows.length], ...counts]){
  const choose=()=>{filter=name;filterCases();};
  const target=click(name+" "+count,choose);
  target.dataset.name=name;
  $("#kinds").append(target);
  if(name==="全部")continue;
  const link=node("a");
  link.href="#results"; link.onclick=()=>{$("#query").value="";choose();};
  const label=node("span",name,"dot");
  label.dataset.tone=tone(name);
  $("#tally").append(add(link,node("b",String(count)),label));
  if(count){
    const section=node("i");section.dataset.tone=tone(name);section.style.flex=String(count);
    $("#rollup").append(section);
  }
}
$("#query").oninput=filterCases;
$("#toggle").onclick=()=>{
  const showing=rows.filter(r=>!r.card.hidden);
  const expand=showing.some(r=>!r.card.open);
  for(const {card} of showing)card.open=expand;
  filterCases();
};
$("#cases").addEventListener("toggle",filterCases,true);
filterCases();
function linkToCase(){
  const found=rows.find(r=>r.card.id===location.hash.slice(1));
  if(!found)return;
  filter="全部";$("#query").value="";filterCases(); found.card.open=true;
  found.card.scrollIntoView({block:"start"});
}
window.addEventListener("hashchange",linkToCase);
if(location.hash)requestAnimationFrame(linkToCase);

$("#planCount").textContent=report.phases.length+" 个阶段 · "+report.history.length+" 次验收登记";
for(const item of report.phases){
  const {card,body}=detail(item.phase,item.title,item.checks.length+" / "+item.total+" 项",item.checks.length===item.total?"通过":"未验证");
  add(body,node("h3",item.status),field("交付",item.summary),field("验证",item.verification));
  if(item.gap)body.append(field("未覆盖",item.gap));
  body.append(proof(item.proof));
  const prior=report.history.filter(h=>h.phase===item.phase).slice(0,-1).reverse();
  if(prior.length){
    const history=node("details");
    history.append(add(node("summary"),node("strong","前次记录 · "+prior.length)));
    for (const revision of prior)history.append(add(node("div",null,"body"),node("b",revision.status),node("p",revision.verification),proof(revision.proof)));
    body.append(history);
  }
  $("#phases").append(card);
}
for(const item of report.checks){
  const {card,body}=detail("",item.title,item.state);
  body.append(node("p",item.text),proof(item.proof));
  $("#checks").append(card);
}

const names = {
  acceptedMs:"收到消息（ms）",firstRequestMs:"首次请求（ms）",memberRequestMs:"首次成员请求（ms）",
  firstPublicObservedMs:"可见回复（ms）",finishedObservedMs:"工作完成（ms）",durationMs:"整批完成（ms）",
  overlapMs:"成员请求重叠（ms）",achievedPerMinute:"折算每分钟完成数",cancelAcceptedMs:"接受取消（ms）",
  cancelTerminalObservedMs:"确认取消终态（ms）",cancelDisconnectMs:"接口断开（ms）",modelHoldObservedMs:"接口固定等待（ms）",
  exitTreeObserved:"退出至进程树清空",
  "startup":"原生启动到首页","ai-first":"首次进入 AI 对话",companion:"打开 Agent 侧栏",groups:"我的群组",members:"团队管理",
  "members-close":"退出管理","alpha-first":"首次进群",records:"打开任务栏","records-close":"关闭任务栏",beta:"切至乙群",
  "alpha-return":"返回甲群","home-return":"返回首页","ai-return":"再次进入 AI 对话",split:"分屏",joined:"合并分屏",
  "room-close":"退出群聊",unminimize:"从最小化还原",exit:"真正退出",trayRestore:"托盘重建",trayInteractive:"重建后可操作",
  privateWorkingSetMiB:"进程树私有工作集（MiB）",hostPrivateMiB:"宿主私有提交（MiB）",webviewPrivateMiB:"WebView 私有提交（MiB）",
  threads:"线程",handles:"句柄",processes:"进程",webViewProcesses:"WebView 进程",gdiHost:"宿主 GDI",userHost:"宿主 USER",
  cpuCoresPeak100ms:"CPU 峰值核数（100 ms）",cpuCoresMean:"CPU 平均核数",cpuPercentMachine:"整机 CPU 占比（%）",
  sampleCount:"采样点数",medianSamplingMs:"采样间隔中位（ms）",maxSamplingMs:"最大采样间隔（ms）",
  trayIdlePercentMachine:"托盘空闲 CPU（%）",trayIdlePrivateWorkingSetMiB:"托盘空闲工作集（MiB）",
  dormantPercentMachine:"休眠 CPU（%）",dormantPrivateWorkingSetMiB:"休眠工作集（MiB）",dormantHostPrivateMiB:"休眠宿主提交（MiB）",
};
const number = value => Number.isFinite(value)?value.toLocaleString("zh-CN",{maximumFractionDigits:4}):"—";
const difference = (after,before) => {
  if(!Number.isFinite(after)||!Number.isFinite(before))return "—";
  const delta = after-before;
  return (delta>0?"+":"")+number(delta);
};
function measurements(entries,timed) {
  const raw=$("#raw").checked;
  const table=node("table"),heading=node("tr");
  const labels=[timed?"操作（ms）":"指标","改前中位","本次中位","差值","改前最大","本次最大","差值"];
  if(timed)labels.push("判定");
  if(raw)labels.push("改前各轮","本次各轮");
  for(const label of labels)heading.append(node("th",label));
  table.append(add(node("thead"),heading));
  const body=node("tbody");
  for(const {name,before,after} of entries) {
    const row=node("tr");
    const label=node("td",names[name] || name);label.title=name;row.append(label);
    for(const key of ["median","max"]){
      row.append(node("td",number(before?.[key])),node("td",number(after?.[key])));
      row.append(node("td",difference(after?.[key],before?.[key]),timed && after?.[key]-before?.[key]>500?"delta":""));
    }
    if(timed){
      const known=after?.verdict;
      const relative=after?.max-before?.max>500 || after?.median-before?.median>500;
      const ceiling=after?.limit ?? before?.limit;
      const judgement=relative || (Number.isFinite(ceiling) && after?.max>ceiling) ? "失败" : known || "未验证";
      row.append(add(node("td"),badge(judgement)));
    }
    if(raw)for(const data of [before,after])row.append(add(node("td"),node("code",data?.raw?.map(number).join("　") || "—")));
    body.append(row);
  }
  table.append(body);
  return add(node("div",null,"grid-wrap"),table);
}
function renderMeasures() {
  const m=report.measures[Number($("#workload").value)];
  if(!m)return;
  const platform=m.machine;
  const info=node("p","Windows "+platform.windows+" · "+platform.cpu+" · "+(m.latency[0]?.before?.n ?? "—")+" 轮改前 / "+(m.latency[0]?.after?.n ?? "—")+" 轮本次","sub");
  const panel=$("#measures");
  panel.replaceChildren(proof([m.before,m.after,...(m.proof??[])].filter(Boolean)),info);
  if(m.note)panel.append(node("p",m.note));
  panel.append(measurements(m.latency,true),node("h3","资源采样"),measurements(m.resources,false));
  if (report.throughput) {
    const {values,before,after,completed,stopped} = report.throughput;
    const {card,body} = detail("G2","双群并发与取消",completed+" 项交付 · "+stopped+" 次取消","通过");
    card.id = "throughput";
    card.open = $("#throughput")?.open ?? false;
    body.append(node("p","此项采用独立的三轮双群负载，不随上方冷暖窗口切换。每轮双群各执行一项工作，另开一项后取消。固定本机接口延迟约 1 秒。可见回复与完成耗时包含探测间隔。每分钟完成数按每批折算，不能代表持续处理能力。"),
      node("p","改前退出清理列表共 "+report.throughput.baselineCleanup+" 个进程，本次为 0。此项只判定交付、取消与重启，退出时限另见 A23。"),
      measurements(values,false),proof([before,after]));
    $("#throughputData").replaceChildren(card);
  }
}
for(const [i,item] of report.measures.entries())$("#workload").add(new Option(item.title,String(i)));
$("#workload").onchange=renderMeasures;
$("#raw").onchange=renderMeasures;
renderMeasures();
