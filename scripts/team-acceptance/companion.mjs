import { mkdir, writeFile } from "node:fs/promises";
import { join } from "node:path";
import { chromium, openPage } from "./page.mjs";
import { replies } from "./fixture.mjs";
import { alpha, beta, button, ordinaryPage, room, selectors, settle, tab, taskButton } from "./scenarios.mjs";

const [, , dist, folder] = process.argv;
await mkdir(folder, { recursive: true });
const browser = await chromium.launch({ headless: true });
const checks = [], errors = [];
function check(name, pass, evidence) {
  checks.push({ name, pass: !!pass, evidence });
}
const names = ["计划.txt", "核对.txt"];
const drafts = ["草稿甲 · 先核实日期入口", "草稿乙 · 搜索按钮在右侧"];
const work = replies.list_ai_chat_groups[0];
const active = {
  taskId: "00000901-0000-4000-8000-000000000001",
  conversationId: replies.list_ai_chat_conversations.items[0].id,
  modelConfigId: replies.list_ai_models[0].id,
  userMessageId: "00000902-0000-4000-8000-000000000001",
  assistantMessageId: "00000903-0000-4000-8000-000000000001",
  generationKind:"chat", agentExecution:true, contextCompression:false, status:"running",
};
replies.subscribe_ai_chat_task = active;
replies.list_ai_chat_conversations.activeTasks = [active];
work.projectDirectory = "D:\\DeveloperToolbox\\Team-Implementation-1228\\harness\\sample-project";
replies.list_ai_project_files = names.map(name => ({ name, kind: "file" }));
replies.read_ai_project_file = { kind: "text", revision: "isolated-v1", content: "磁盘中的初稿" };
let page;
try {
  ({ page } = await openPage(browser, { dist }, "app", errors));
  const shot = async name => {
    await settle(page);
    await page.screenshot({ path: join(folder, name + ".png"), animations: "disabled" });
  };
  await ordinaryPage(page, "app");
  const side = page.locator(".ai-chat-companion");
  const primary = page.locator(".ai-chat-main__panels");
  const editor = name => side.locator('.cm-content[aria-label="' + name + '"]');
  const files = side.getByRole("tablist", { name: "已打开的文本文件" });
  const plan = files.getByRole("tab").filter({ hasText: names[0] });
  const chosen = () => files.getByRole("tab", { selected: true }).innerText();
  await side.getByRole("button", { name: "文件", exact: true }).click();
  for (const [index, name] of names.entries()) {
    await side.getByRole("tree", { name: "项目文件" }).getByText(name, { exact: true }).click();
    await editor(name).waitFor();
    await editor(name).click();
    await page.keyboard.press("Control+a");
    await page.keyboard.insertText(drafts[index]);
    await side.getByText("未保存", {exact:true}).first().waitFor();
    check(name + " 可编辑", (await editor(name).innerText()).includes(drafts[index]));
  }
  await plan.click();
  const firstKey = await side.locator(".ai-chat-companion__tab-select[aria-selected=true]").getAttribute("id");
  const opened = await files.getByRole("tab").allInnerTexts();
  check("展开辅助区保留两个编辑标签", opened.length === 2 && (await chosen()).includes(names[0]) &&
    await button(page, "退出侧边栏全屏").isVisible(), opened);
  await shot("01-files");
  const currentChat = () => page.evaluate(() => Object.values(window.teamTrace.activeChat));
  const original = await currentChat();
  check("切群前活动会话只有一个接收者", original.length === 1 && original[0] === active.taskId, original);
  await tab(page, "群组").click();
  await room(page, alpha).click();
  const input = page.locator(selectors.input);
  await input.fill("甲群的输入，未发送");
  await settle(page);
  const gap = await page.evaluate(() => {
    const sidebar = document.querySelector(".ai-chat-sidebar").getBoundingClientRect();
    const chat = document.querySelector(".team-chat").getBoundingClientRect();
    return chat.left - sidebar.right;
  });
  check("辅助区全屏后进群无叠压", !(await primary.isVisible()) && !(await side.isVisible()) && Math.abs(gap) <= 2, gap);
  await taskButton(page).click();
  const divider = page.getByLabel("调整群聊与右栏宽度");
  const index = page.locator(".team-records");
  const record = page.locator(".team-record");
  const panel = page.locator(".team-room-side");
  await panel.waitFor();
  const resize = async target => {
    const box = await divider.boundingBox();
    const width = (await panel.boundingBox()).width;
    const x = box.x + box.width/2, y = box.y + box.height/2;
    await page.mouse.move(x, y);
    await page.mouse.down();
    await page.mouse.move(x + width - target, y, {steps: 12});
    await page.mouse.up();
    await settle(page);
    return (await panel.boundingBox()).width;
  };
  const narrow = await resize(475);
  check("拖动至窄栏仅显示任务列表", narrow < 536 && await index.isVisible() && !(await record.isVisible()), narrow);
  await index.locator("button.team-task").first().click();
  check("点一次到执行记录", await record.isVisible() && !(await index.isVisible()));
  await shot("02-compact");
  const wide = await resize(665);
  check("拖宽时搜索、任务与记录同屏", wide >= 536 && await index.isVisible() &&
    await record.isVisible() && await page.getByLabel("搜索任务").isVisible(), wide);
  await button(page, "放大面板").click();
  await settle(page);
  await button(page, "还原面板").click();
  await settle(page);
  await shot("03-restored");
  await button(page, "关闭面板").click();
  await room(page, beta).click();
  check("乙群独立草稿", await input.inputValue() === "");
  await input.fill("乙群的输入，未发送");
  await room(page, alpha).click();
  check("甲群草稿不丢", (await input.inputValue()) === "甲群的输入，未发送");
  await tab(page, "项目").click();
  await editor(names[0]).waitFor();
  const restored = await files.getByRole("tab").allInnerTexts();
  const restoredKey = await side.locator(".ai-chat-companion__tab-select[aria-selected=true]").getAttribute("id");
  check("选中标签、辅助区实例及全屏状态保持", firstKey && firstKey === restoredKey &&
    (await chosen()).includes(names[0]) && JSON.stringify(opened) === JSON.stringify(restored) &&
    await button(page,"退出侧边栏全屏").isVisible(), {firstKey, restoredKey, restored});
  const preserved = [];
  for (const name of names) {
    await files.getByRole("tab").filter({hasText:name}).click();
    await editor(name).waitFor();
    preserved.push(await editor(name).innerText());
  }
  check("两个未保存内容分别还原", preserved.every((text,i)=>text.includes(drafts[i])), preserved);
  await shot("04-returned");
  const trace = await page.evaluate(() => window.teamTrace);
  const after = await currentChat();
  check("切回原会话连接同一运行且没有重复订阅", after.length === 1 && after[0] === active.taskId &&
    trace.chatHistory.every(row=>row.taskId===active.taskId) && !trace.counts.cancel_ai_chat_task, trace.chatHistory);
  check("未写盘、无任务重跑和残余群组订阅", !trace.counts.save_ai_file_source &&
    !trace.actions.some(a=>a.kind === "send") && !trace.subscriptions.length &&
    !trace.unknown.length, {counts:trace.counts,subscriptions:trace.subscriptions,unknown:trace.unknown});
} catch (error) {
  errors.push(error.stack);
  if (page && !page.isClosed()) await page.screenshot({path:join(folder,"failure.png")});
} finally {
  await browser.close();
  check("页面、命令和脚本无异常", errors.length===0, errors);
  const failed = checks.filter(c=>!c.pass);
  await writeFile(join(folder,"checks.json"), JSON.stringify({checks,errors},null,2));
  console.log({passed:checks.length-failed.length,total:checks.length,failed});
  if (failed.length) process.exitCode=1;
}
