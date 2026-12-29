import { strict as assert } from "node:assert";
import { mkdir } from "node:fs/promises";
import { join } from "node:path";
import { chromium, openPage } from "./page.mjs";
import { team } from "./fixture.mjs";
import { alpha, beta, button, room, settle, tab } from "./scenarios.mjs";

const [, , dist, folder] = process.argv;
await mkdir(folder, {recursive:true});
const browser = await chromium.launch({headless:true});
const errors = [];
for(const message of team.messages) if(message.author) message.author.position = "";
team.members[3].position = "";
const names = team.members.map(m=>m.name);
let page;
try {
  ({page} = await openPage(browser, {dist}, "app", errors));
  page.setDefaultTimeout(5000);
  await tab(page,"群组").click();
  await room(page,alpha).click();
  const info = page.getByRole("switch",{name:"显示智能体姓名"});
  const open = async () => {
    await settle(page);
    if(!await info.isVisible()) await button(page,/^(群信息|群组设置)$/).click();
    await info.waitFor();
    await settle(page);
  };
  const verify = async shown => {
    await settle(page);
    assert.equal(await info.isChecked(),shown);
    const labels = await page.locator(".team-message-meta,.team-room-info .team-directory-entry").allTextContents();
    assert(labels.some(v=>v.includes("产品经理")));
    assert(labels.some(v=>v.includes("前端工程师（2）")));
    assert(labels.some(v=>v.includes("未设置岗位")));
    assert.equal(labels.some(v=>names.some(n=>v.includes(n))),shown);
    const meta = await page.locator(".team-message-meta").allTextContents();
    assert(meta.length>0 && meta.some(v=>v.includes("设计师") || v.includes("产品经理")));
    assert.equal(meta.some(v=>names.some(n=>v.includes(n))),shown);
    if(!shown)assert.equal(await page.locator(".team-workroom img.team-avatar[title]").count(),0);
    console.log(shown,labels);
  };
  await open();
  await verify(true);
  await info.click();
  await verify(false);
  await page.screenshot({path:join(folder,"hidden.png")});
  await button(page,/^(指定成员|提及成员)$/).click();
  await settle(page);
  const entries=await page.getByRole("option").allTextContents();
  assert(entries.length && !entries.some(v=>names.some(n=>v.includes(n))));
  await page.keyboard.press("Escape");
  await room(page,beta).click();
  await room(page,alpha).click();
  await open();
  await verify(false);
  await info.click();
  await verify(true);
  assert.deepEqual(errors,[]);
} catch(error) {
  if(page)await page.screenshot({path:join(folder,"debug.png")});
  throw error;
} finally {
  await browser.close();
}
