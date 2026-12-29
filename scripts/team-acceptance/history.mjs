import { writeFile } from "node:fs/promises";
import { chromium, openPage } from "./page.mjs";
import { team } from "./fixture.mjs";
import { alpha, beta, ordinaryPage, room, selectors, settle, tab, taskButton } from "./scenarios.mjs";

const [, , dist, report] = process.argv;
const browser = await chromium.launch({headless:true});
const runs = [], sidebar = [], errors = [];
const original = team.messages;
const first = original.find(m=>m.roomId===team.rooms[0].id && !m.author);
const reply = original.find(m=>m.roomId===first.roomId && m.author);
const long = "测试虚拟列表切换时保留消息及行内位置。\n".repeat(26);
try {
 for(const count of [8, 140]) {
  const chat = Array.from({length:count},(_,i)=>({
    ...(i%4 ? reply : first), unread:false, fileIds:[],taskIds:[],
    id:"0000ffff-0000-4000-8000-"+String(i+1).padStart(12,"0"),seq:i+1,
    body:(i%4 ? long : "确认")+" "+(i+1),
    createdAt:new Date(Date.parse(first.createdAt)+1000*i).toISOString(),
  }));
  team.messages = [...chat,...original.filter(m=>m.roomId!==first.roomId)];
  const { page } = await openPage(browser,{dist},"app",errors);
  await page.evaluate(()=>{
    window.teamResizeErrors=[];
    window.addEventListener("error", event=>window.teamResizeErrors.push(event.message));
  });
  await page.setViewportSize({width:1077,height:540});
  await ordinaryPage(page,"app");
  await page.addStyleTag({content:".team-chat .team-history-wrap {height:96px; flex:0 0 96px}"});
  await tab(page,"群组").click();
  const open = async name=>{
    await room(page,name).click();
    await page.locator(selectors.history).waitFor();
    await settle(page);
    await page.waitForTimeout(180);
  };
  await open(alpha);
  const reduced = await page.addStyleTag({content:".ai-chat-sidebar {height:280px!important; align-self:flex-start}"});
  await settle(page);
  const badge = page.locator(".team-navigation .team-unread").first();
  await badge.waitFor({state:"attached"});
  const dimensions = await badge.evaluate(el => {
    const controls=document.querySelector(".ai-chat-sidebar__controls");
    const nav=el.closest("nav"), pane=el.closest(".ai-chat-sidebar");
    const hit=target=>{
      target.scrollIntoView({block:"nearest"});
      const r=target.getBoundingClientRect();
      const actual=document.elementFromPoint(r.left + r.width/2, r.top+r.height/2);
      return target.contains(actual);
    };
    const first=hit(controls.querySelector("button"));
    const bottom=hit(controls.lastElementChild);
    const clickable=hit(el);
    return {height:pane.clientHeight,roomList:nav.clientHeight,commands:controls.clientHeight,
      scrollHeight:controls.scrollHeight,unread:el.textContent,first,bottom,clickable};
  });
  sidebar.push({count,...dimensions,pass:dimensions.height<=280 && dimensions.roomList>0 &&
    dimensions.clickable && dimensions.bottom && dimensions.first && Number(dimensions.unread)>0});
  if(count===8) await page.locator(".ai-chat-sidebar").screenshot({path:report+".split.png"});
  await reduced.evaluate(node=>node.remove());
  await settle(page);
  const root=page.locator(selectors.history);
  const snap=()=>root.evaluate(el=>{
    const top=el.getBoundingClientRect().top;
    const first=[...el.querySelectorAll("[data-team-message]")].find(r=>r.getBoundingClientRect().bottom>top);
    return {offset:first?.getBoundingClientRect().top-top,id:first?.dataset.teamMessage,
      top:el.scrollTop, height:el.clientHeight,total:el.scrollHeight};
  });
  for(const kind of ["top","middle","deep","last"]) {
    await root.evaluate((el,kind)=>{
      el.scrollTop=kind==="last"?el.scrollHeight:kind==="deep"?el.scrollHeight*.57:0;
    },kind);
    await settle(page);
    if(kind==="middle" || kind==="deep") {
      await root.evaluate((el,mid)=>{
        const rect=el.getBoundingClientRect();
        const item=[...el.querySelectorAll("[data-team-message]")].find(n=>n.getBoundingClientRect().height>200 && n.getBoundingClientRect().bottom>rect.top);
        if(!item)throw Error("没有可定位的长消息");
        el.scrollTop+=item.getBoundingClientRect().top-rect.top+(mid?32:174);
      },kind==="middle");
    }
    await page.waitForTimeout(200);
    const before=await snap();
    await open(beta);
    await open(alpha);
    const after=await snap();
    const delta=after.offset-before.offset;
    runs.push({count,kind,before,after,delta,pass:Boolean(before.id && before.id===after.id && Math.abs(delta)<=1)});
  }
  await taskButton(page).click();
  await settle(page);
  for(let i=0;i<4;i++){
    await page.locator('.team-room-head > button[title="放大面板"], .team-room-head > button[title="还原面板"]').click();
    await settle(page);
    await page.waitForTimeout(100);
  }
  errors.push(...await page.evaluate(()=>window.teamResizeErrors));
  await page.context().close();
 }
} finally {
 await browser.close();
 const failed=[...runs,...sidebar].filter(r=>!r.pass);
 await writeFile(report, JSON.stringify({runs,sidebar,errors},null,2));
 console.log({passed:runs.length+sidebar.length-failed.length,total:runs.length+sidebar.length,sidebar,errors,failed});
 if(failed.length || errors.length) process.exitCode=1;
}
