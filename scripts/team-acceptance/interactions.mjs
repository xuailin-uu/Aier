import { mkdir, writeFile } from "node:fs/promises";
import { join } from "node:path";
import { chromium, openPage } from "./page.mjs";
import { team } from "./fixture.mjs";
import { alpha, beta, capture, ordinaryPage, room, selectors, settle, tab } from "./scenarios.mjs";

const [, , dist, folder] = process.argv;
await mkdir(folder, {recursive: true});
const browser = await chromium.launch({headless: true});
const checks = [], errors = [];
const save = (name, value) => writeFile(join(folder,name),JSON.stringify(value,null,2));
function check(name, pass, details) {
  checks.push({name,pass:!!pass,details});
  if(!pass)process.exitCode=1;
}
const work=team.turns[0];
const step=work.jobs[3];
const run=structuredClone(work.jobs[0].attempts[0]);
const sample = {
  input:{path:"src/config/search.json"},
  result:{months:2,sync:{target:"city",keepDates:true}},
};
Object.assign(run, {conversationId:"fixture-ui-run",id:"fixture-ui-reply", content:"先核对搜索配置，确认能否沿用项目里的双月日期组件。日期范围可以直接复用，切换城市时保留有效日期。"});
Object.assign(run.toolCalls[0], {id:"fixture-ui-tool",arguments: JSON.stringify(sample.input),output: JSON.stringify(sample.result),textOffsetUtf16:run.content.indexOf("。")+1,durationMs:24});
Object.assign(step,{status:"running", report:"",acceptance:"切换城市后保留有效日期", runIds:[run.conversationId], attempts:[run]});
work.status="running";
work.jobs[4].status="queued";
work.jobs.forEach((job,i)=>{
  if(i>3)return;
  if(!job.runIds.length)job.runIds.push("fixture-work-"+i);
  work.usage.push({
    requestId:"sample-"+i,runId:job.runIds[0],memberId:job.memberId,phase:"work",
    model:"本地样本",provider:"隔离适配器",status:"completed",createdAt:work.createdAt,
    inputTokens:210*(i+1),outputTokens:116*(i+1),cost:null,currency:null,elapsedMs:240,
  });
});
const add = (n,title,done,total)=>{
  const workId="fixture-task-"+n;
  const jobs=work.jobs.slice(0,total).map((job,i)=>({...job,id:workId+"-"+i,
      goal:title+" · "+(i+1), attempts:[],runIds:[],status:i<done?"done":"queued"}));
  team.turns.push({...work,id:workId,taskId:workId,title,jobs,usage:[],status:total===done?"done":"running",
      createdAt:"2026-12-28T0"+n+":40:00Z"});
};
add(4,"订单流程联调",2,4);
add(3,"目的地搜索接口",1,1);
add(2,"确认品牌配色",1,1);
add(1,"首屏交互走查",1,1);
const talk=team.messages.filter(m=>m.roomId===work.roomId);
talk.at(-2).targetIds=team.rooms[0].memberIds;
talk.forEach(m=>{m.unread=false;});
process.env.TEAM_RICH_DEMO="1";
let page;
try {
  ({page}=await openPage(browser,{dist},"app",errors));
  const first={errors};
  await capture(page,"app",folder,first);
  await save("states.json",first);
  const wide=first.snapshots["05-tasks"].elements;
  check("首次聊天与右栏等宽",Math.abs(wide.chat.width-wide.panel.width)<=1,[wide.chat.width,wide.panel.width]);
  check("辅助栏切换与草稿",first.observed.returnedCompanion && first.observed.alphaDraftRestored && first.observed.betaDraftEmpty && !first.observed.ordinaryStillRendered);
  check("仅工作计划进入任务记录",first.observed.praiseInTaskList===false);
  await page.context().close();
  const body = Array.from({length:120},(_,i)=>"第 "+(i+1)+" 行，保留正文与换行。").join("\n");
  talk.at(-1).body=body;
  ({page}=await openPage(browser,{dist},"app",errors));
  await page.context().grantPermissions(["clipboard-read","clipboard-write"],{origin:"https://team.test"});
  await ordinaryPage(page,"app");
  await tab(page,"群组").click();
  await room(page,alpha).click();
  const more=page.getByRole("button",{name:"展开全文"});
  await more.waitFor();
  await settle(page);
  const content=page.locator(".team-bubble-body").filter({hasText:"第 120 行"});
  const area=()=>content.evaluate(el=>[el.clientHeight,el.scrollHeight]);
  const [preview,full]=await area();
  check("长文折叠保留全文",full>preview && preview>0,[preview,full]);
  await page.screenshot({path:join(folder,"preview.png")});
  await content.click({button:"right"});
  await page.getByRole("menuitem",{name:"复制"}).click();
  const clipboard=await page.evaluate(()=>navigator.clipboard.readText());
  check("折叠状态复制 120 行原文",clipboard===body,{characters:clipboard.length,lines:clipboard.split("\n").length});
  await more.click();
  await settle(page);
  const [open,needed]=await area();
  check("展开后完整显示",open===needed && open>preview,[open,needed]);
  const root=page.locator(selectors.history);
  const before=await content.boundingBox();
  const bounds=await root.boundingBox();
  await root.evaluate((el,amount)=>{el.scrollTop+=amount;},before.y-bounds.y+open/2);
  await settle(page);
  await page.mouse.click(before.x+32,bounds.y+bounds.height/2,{button:"right"});
  const menu=page.getByRole("menu");
  await menu.waitFor();
  await settle(page);
  const rect=await menu.boundingBox();
  const margins=[rect.x-bounds.x,rect.y-bounds.y,bounds.x+bounds.width-rect.x-rect.width,bounds.y+bounds.height-rect.y-rect.height];
  check("展开后在高气泡中段右键仍可用",Math.min(...margins)>=8,margins);
  await page.screenshot({path:join(folder,"long-menu.png")});
  await page.keyboard.press("Escape");
  await page.getByRole("button",{name:"收起全文"}).click();
  await settle(page);
  await more.waitFor();
  check("长文可反复展开并收回",(await area())[0]===preview);
  await page.getByRole("button",{name:"搜索会话",exact:true}).first().click();
  const finder=page.getByLabel("搜索群组和群消息");
  await finder.fill("日期选择器");
  const match=page.getByRole("navigation",{name:"群组搜索结果"}).getByRole("button").filter({hasText:"我来接日期选择器"});
  await match.waitFor();
  await match.click();
  await page.locator("[data-highlight=true]").filter({hasText:"我来接日期选择器"}).waitFor();
  check("搜索会话命中群消息并回跳",await finder.isVisible());
  await page.screenshot({path:join(folder,"find-group.png")});
  await finder.fill("数据分析组");
  const roomHit=page.getByRole("navigation",{name:"群组搜索结果"}).getByRole("button").filter({hasText:"数据分析组"});
  await roomHit.click();
  await page.locator(".team-room-title").filter({hasText:"数据分析组"}).waitFor();
  await finder.press("Escape");
  check("按群名切换，退出搜索还原群列表",await page.getByRole("navigation",{name:"群组列表"}).isVisible());
  const change=patch=>page.evaluate(([roomName,patch])=>window.teamFixtureReply(roomName,patch),[beta,patch]);
  const pending={id:"pending-reply", text:"核对下上周的数据。",status:"planning"};
  await change(pending);
  const original=page.locator('[data-team-message="pending-reply"]');
  await original.waitFor();
  const initialBody=await original.innerText();
  const reason="分工对象不在本群";
  const declined={id:pending.id,status:"failed",summary:reason};
  await change(declined);
  const alert=page.locator("[data-sonner-toast]").filter({hasText:"群组回复未完成"});
  await alert.waitFor();
  const read=original.getByRole("button",{name:"暂无阅读记录，回复异常"});
  await read.click();
  await page.locator(".team-read-details").getByText(reason,{exact:true}).waitFor();
  check("未生成任务时保留原文和回执，错误收入阅读浮层", (await original.innerText())===initialBody &&
    !await original.locator(".team-task-link").count() && (await alert.count())===1 && (await alert.innerText()).includes(reason));
  await page.mouse.move(0,0);
  await alert.waitFor({state:"detached",timeout:10000});
  await page.locator(".team-read-details").getByText(reason,{exact:true}).waitFor();
  await page.screenshot({path:join(folder,"failed-reply.png")});
  await page.keyboard.press("Escape");
  await change(declined);
  await settle(page);
  await room(page,alpha).click();
  await room(page,beta).click();
  await read.waitFor();
  await settle(page);
  check("切群与重复投递保留异常入口，不重复弹出旧错误",!(await alert.count()));
  const inputAfter=page.locator(selectors.input);
  await inputAfter.fill("还没发出去的分析草稿");
  await page.evaluate(()=>window.teamFixtureInterrupt());
  const warning=page.getByRole("alert").filter({hasText:"群消息同步中断"});
  await warning.waitFor();
  check("缺页时保留已核实的消息和未发草稿", await read.isVisible() && await inputAfter.inputValue()==="还没发出去的分析草稿");
  await page.screenshot({path:join(folder,"sync-failure.png")});
  const retrySync=warning.getByRole("button",{name:"重新连接"});
  await retrySync.click();
  await page.locator('[title="隔离订阅已断开"]').waitFor();
  check("订阅仍断开时不能把一次快照当作重连成功",await warning.isVisible());
  await retrySync.click();
  await warning.waitFor({state:"hidden"});
  await settle(page);
  const activeSubscriptions=await page.evaluate(()=>window.teamTrace.subscriptions.length);
  check("重新连接只保留一个订阅，原草稿可继续编辑",activeSubscriptions===1 && await read.isVisible() &&
    await inputAfter.inputValue()==="还没发出去的分析草稿", {activeSubscriptions});
  await change({id:"after-reconnect",text:"重新连接后的消息",status:"planning"});
  await page.locator('[data-team-message="after-reconnect"]').waitFor();
  check("新修订只应用一次",await page.locator('[data-team-message="after-reconnect"]').count()===1);
  check("无未处理 IPC",!(await page.evaluate(()=>window.teamTrace.unknown.length)));
} catch(error){
  errors.push(error.stack);
  if(page&&!page.isClosed())await page.screenshot({path:join(folder,"failure.png")});
} finally {
  await browser.close();
  check("无脚本及页面异常",!errors.length,errors);
  await save("interaction-results.json",{checks,errors});
  console.log(JSON.stringify({passed:checks.filter(c=>c.pass).length,total:checks.length,failed:checks.filter(c=>!c.pass)}));
}
