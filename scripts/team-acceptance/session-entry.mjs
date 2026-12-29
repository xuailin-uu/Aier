import { mkdir, writeFile } from "node:fs/promises";
import { strict as assert } from "node:assert";
import { join } from "node:path";
import { chromium, openPage } from "./page.mjs";
import { replies, team } from "./fixture.mjs";
import { alpha, button, room, settle, tab } from "./scenarios.mjs";

const [, , dist, folder] = process.argv;
await mkdir(folder, {recursive:true});
const browser = await chromium.launch({headless:true});
const log = { errors: [], cases: [] };
const conversation = replies.list_ai_chat_conversations.items[0];
const model = team.turns.flatMap(t=>t.jobs).flatMap(j=>j.attempts)[0];
const filename = "最早一页的参考说明.txt";
let page;

function workHistory() {
  const pageCount = 4;
  const perPage = 24;
  conversation.messageCount = perPage * pageCount;
  const data = {};
  for(let i=0; i<pageCount; i++) {
    const top = perPage*i + 1;
    const cursor = i === pageCount-1 ? 0 : top + perPage;
    const items = Array.from({length:perPage},(_,index)=>{
      const sequence = top+index;
      const id = (10000+sequence).toString(16).padStart(8,"0")+"-0000-4000-8000-000000000001";
      const user = sequence % 2 === 1;
      const attachments = sequence === 2 ? [{
        id:"10123456-0000-4000-8000-000000000001",fileName:filename,mediaType:"text/plain",size:12,
      }] : [];
      return {
        ...model,sequence,id,conversationId:conversation.id,role:user?"user":"assistant",
        content:user ? "第 "+sequence+" 条消息，核对首页说明" : "第 "+sequence+" 条消息，首页介绍已确认。",
        toolCalls:[],attachments,
      };
    });
    data[cursor] = {items,hasMore:i>0,nextBeforeSequence:i ? top : null};
  }
  return data;
}

const sample = async label => {
  const result = await page.evaluate(label=>({
    label,
    reads:window.teamTrace.historyRequests.slice(),
    unknown:window.teamTrace.unknown,
    subscriptions:window.teamTrace.subscriptions.length,
    summaries:performance.getEntriesByType("resource")
      .filter(item=>/\/ChatArtifacts-[^/]+\.js$/.test(item.name)).length,
    viewport:Array.from(document.querySelectorAll(".ai-chat-stage .ai-element-conversation__viewport")).map(el=>({
      top:el.scrollTop,bottom:el.scrollHeight-el.clientHeight-el.scrollTop,
    })),
    now:performance.now(),
  }),label);
  log.cases.push(result);
  return result;
};
try {
  ({page} = await openPage(browser,{ dist, history:workHistory() },"app",log.errors));
  page.setDefaultTimeout(9000);
  const summary = button(page, "会话摘要");
  await page.getByText("第 96 条消息，首页介绍已确认。",{exact:true}).first().waitFor();
  await summary.waitFor();
  await settle(page);
  const before = await sample("进入普通会话");
  await tab(page,"群组").click();
  await room(page,alpha).click();
  await settle(page);
  const group = await sample("切到群聊");
  await tab(page,"项目").click();
  await summary.waitFor();
  await settle(page);
  const returned = await sample("返回普通会话");
  await page.evaluate(()=>{
    const target = document.querySelector('[aria-label="会话摘要"]');
    target.addEventListener("click",()=>{window.summaryStarted=performance.now();},{once:true});
  });
  await summary.click();
  const popup = page.locator(".chat-artifacts");
  await popup.getByTitle(filename,{exact:true}).waitFor();
  const opened = await sample("打开会话摘要");
  log.clickToOldestArtifactMs = opened.now - await page.evaluate(()=>window.summaryStarted);
  await page.screenshot({path:join(folder,"summary.png")});
  await page.keyboard.press("Escape");
  await popup.waitFor({state:"hidden"});
  const viewport = page.locator(".ai-chat-stage .ai-element-conversation__viewport");
  await viewport.hover();
  await page.mouse.wheel(0, -10000);
  await page.waitForFunction(count=>window.teamTrace.historyRequests.length>count,opened.reads.length);
  await settle(page);
  const paged = await sample("主动上翻普通会话");
  await tab(page,"群组").click();
  await room(page,alpha).waitFor();
  await settle(page);
  const back = await sample("关闭摘要后回群");
  await tab(page,"项目").click();
  await summary.waitFor();
  await settle(page);
  const restored = await sample("留在普通会话原阅读位置");
  assert.equal(back.subscriptions, 1);
  assert.equal(restored.subscriptions, 0);
  assert.ok(paged.viewport[0].bottom > 4 && Math.abs(paged.viewport[0].top-restored.viewport[0].top) <= 1,
    "切群前后的历史位置不一致");
  assert.deepEqual(restored.reads,paged.reads);
  assert.deepEqual(back.unknown, []);
  assert.deepEqual(log.errors, []);
  for (const row of [before,group,returned]) {
    assert.deepEqual(row.reads,[0],row.label+" 提前读取了旧页");
    assert.equal(row.summaries,0,row.label+" 提前加载了会话摘要");
  }
  assert.deepEqual(opened.reads,[0,73,49,25]);
  assert.ok(returned.viewport[0].bottom <= 4, "没有回到会话末尾");
  assert.deepEqual(paged.reads,[0,73,49,25,73]);
  assert.deepEqual(back.reads,paged.reads);
} catch(error) {
  log.errors.push(error.stack);
  if (page && !page.isClosed()) await page.screenshot({ path:join(folder,"failure.png") });
  process.exitCode=1;
} finally {
  await browser.close();
  await writeFile(join(folder,"result.json"), JSON.stringify(log,null,2));
  console.log(JSON.stringify(log));
}
