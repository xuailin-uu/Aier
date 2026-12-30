import assert from "node:assert/strict";
import { existsSync } from "node:fs";
import { rm } from "node:fs/promises";
import { delimiter, join } from "node:path";
import { pathToFileURL } from "node:url";
import { createServer } from "vite";
import { createBuildTempDir } from "./build-storage.mjs";

const entry = process.env.PATH.split(delimiter)
  .map(dir => join(dir, "..", "playwright", "index.mjs")).find(existsSync);
const { chromium } = await import(pathToFileURL(entry).href);
const cacheDir = process.env.TRANSFER_VITE_CACHE || await createBuildTempDir("terminal-transfer-");
const fixture = String.raw`
import { createRoot } from "react-dom/client";
import { createElement as h } from "react";
import { MemoryRouter } from "react-router-dom";
import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import { mockIPC } from "@tauri-apps/api/mocks";
import { LocalTerminalPage } from "/src/features/local-terminal/LocalTerminalPage.tsx";
import { useApplyTheme } from "/src/components/shell/AppShell.tsx";
import { useUiStore } from "/src/stores/ui-store.ts";
import "/src/styles/tokens.css";
import "/src/styles/app.css";
import "@xterm/xterm/css/xterm.css";
const host = {id:"a",input:{name:"测试主机",parentId:null,notes:"",expiresAt:null,
  target:{kind:"ssh",username:"test",host:"example.test",port:22,authentication:{method:"none"}}}};
const local = "D:\\下载";
const remote = "/srv/incoming";
const size = 1048576;
const location = path => ({displayPath:path, directoryRef:path.startsWith("/")?path:"ref:"+path});
const entry = (path,name,dir=false) => {
  const full=path+(path.startsWith("/")?"/":"\\")+name;
  return {name,displayPath:full,entryRef:location(full).directoryRef,isDirectory:dir,
    isHidden:name.startsWith("."),isSymlink:false,sizeBytes:dir?null:size,modifiedAt:"2026-12-30T06:00:00Z"};
};
const scope = path => ({...location(path),initialRef:location(path).directoryRef});
const caps = {commandBlocks:false,cwdTracking:true,exitCode:false,bracketedPaste:false};
window.requests=[]; window.controls=[]; window.starts=0; window.reads=0;
window.setTheme=useUiStore.getState().setTheme;
mockIPC((cmd,args) => {
  const request=args?.request;
  switch(cmd) {
    case "get_ssh_session_metrics": return {username:"test",host:"connected.test",port:22,metricsAvailable:false};
    case "list_terminal_assets": return {assets:[host],revision:1};
    case "list_terminal_profiles": return [{kind:"powerShell7",available:true,capabilities:caps}];
    case "restore_terminal_workspace": return {schemaVersion:1,activeTabId:"ssh",fileTreeWidth:360,
      tabs:[{id:"ssh",title:"SSH fixture",customTitle:true,color:"none",splitRatio:50,activePaneId:"pane",
        panes:[{id:"pane",shellKind:"bash",lastKnownCwd:null,terminalAssetId:"a"}]}]};
    case "start_terminal_session": window.starts++; return {taskId:"t",sessionId:"s",capabilities:caps,initialCwd:remote};
    case "list_file_drives": return [{id:"downloads",label:"下载",displayPath:local,kind:"profile"}];
    case "open_file_manager_scope": return scope(local);
    case "open_remote_directory_scope": return scope(remote);
    case "resolve_directory_path":
    case "resolve_remote_directory_path": return location(request.path);
    case "list_directory_entries":
    case "list_remote_directory_entries": {
      window.reads++;
      const path=request.path || request.directoryRef.slice(4);
      const onServer=path.startsWith("/");
      const initial=onServer?remote:local;
      return {entries:path===initial?[entry(path,"archive",true),entry(path,onServer?"server.bin":"local.csv"),entry(path,".hidden")]:[],
        parent:path===initial?null:location(initial)};
    }
    case "reveal_entry": window.reveal=request; return {ok:true};
    case "transfer_terminal_entry": {
      window.requests.push(request);
      const send=doneBytes=>args.onProgress.onmessage({doneBytes,totalBytes:size});
      send(0);
      window.advance=()=>send(size/2);
      return new Promise((resolve,reject)=>{
        window.complete=()=>resolve({doneBytes:size,outputPath:request.upload?request.remotePath+"/local.csv":local+"\\server (1).bin"});
        window.fail=()=>reject({code:"ssh.transfer_failed",message:"传输连接中断",requestId:"test"});
        window.cancel=()=>reject({code:"ssh.transfer_cancelled",message:"已取消",requestId:"test"});
      });
    }
    case "control_terminal_entry":
      window.controls.push(request.action);
      if(request.action==="cancel") window.cancel();
      return null;
    default: return null;
  }
});
function Page(){useApplyTheme();return h(LocalTerminalPage);}
createRoot(document.getElementById("root")).render(h(MemoryRouter,{initialEntries:["/terminal/local"]},
  h(QueryClientProvider,{client:new QueryClient({defaultOptions:{queries:{retry:false}}})},h(Page))));
`;
let browser, server, page;
try {
  server = await createServer({
    cacheDir, server: { host: "127.0.0.1", port: 0, hmr: false },
    plugins: [{
      name: "transfer-fixture",
      load(id) { if (id === "\0transfer-fixture") return fixture; },
      configureServer(vite) {
        vite.middlewares.use("/transfer-fixture", async (_, response) => {
          response.setHeader("Content-Type", "text/html");
          response.end(await vite.transformIndexHtml("/transfer-fixture",
            '<!doctype html><html lang="zh-CN"><body><div id="root" style="position:fixed;inset:0"></div><script type="module" src="/@id/__x00__transfer-fixture"></script></body></html>'));
        });
      },
    }],
  });
  await server.listen();
  browser = await chromium.launch();
  page = await browser.newPage({ viewport: { width: 1536, height: 800 }, colorScheme: "dark", reducedMotion: "reduce" });
  const errors = [];
  page.on("pageerror", error => { console.error(error.message); errors.push(error.message); });
  const settle = () => page.evaluate(async () => {
    await document.fonts.ready;
    await new Promise(resolve => requestAnimationFrame(() => requestAnimationFrame(resolve)));
    await Promise.all(document.getAnimations().filter(animation => animation instanceof CSSTransition)
      .map(animation => animation.finished.catch(() => {})));
  });
  const capture = async label => {
    await settle();
    if (process.env.TRANSFER_SCREENSHOTS) await page.screenshot({ path: join(process.env.TRANSFER_SCREENSHOTS, label + ".png") });
  };
  const button = name => page.getByRole("button", { name, exact: true });
  const local = page.getByRole("region", { name: "本机" });
  const remote = page.getByRole("region", { name: "服务器" });
  const file = (side, name) => side.getByRole("row").filter({ hasText: name });
  const status = phase => page.locator('.transfer-row[data-phase="' + phase + '"]');
  await page.goto(new URL("/transfer-fixture", server.resolvedUrls.local[0]).href);
  await page.locator(".terminal-tab__select").click();
  await button("文件传输").click();
  await file(local,"local.csv").waitFor();
  await remote.getByText("test@connected.test:22").waitFor();
  await file(remote,"server.bin").waitFor();
  assert.equal(await button("上传").isDisabled(), true);
  await file(local,"local.csv").click();
  await file(local,"local.csv").hover();
  assert.equal(await button("上传").isEnabled(), true);
  assert.equal(await file(local,"local.csv").getAttribute("data-state"), "selected");
  await page.keyboard.press("Tab");
  assert.ok(await page.locator(":focus-visible").count());
  await capture("browser-dark");
  const handle = page.getByRole("separator", { name: "调整本机与服务器分栏宽度" });
  const widths = () => Promise.all([local, remote].map(async pane => (await pane.boundingBox()).width));
  const [initialLeft, initialRight] = await widths();
  assert.ok(Math.abs(initialLeft - initialRight) < 1);
  await file(local,"local.csv").click();
  await settle();
  const beforeResize = await page.evaluate(() => window.reads);
  const box = await handle.boundingBox();
  const grip = () => handle.evaluate(h => getComputedStyle(h, "::before").backgroundColor);
  const idle = await grip();
  await handle.hover();
  await settle();
  assert.notEqual(await grip(), idle);
  await page.mouse.down();
  await page.mouse.move(box.x + 140, box.y + box.height / 2, { steps: 10 });
  await page.mouse.up();
  await capture("browser-resized");
  const [left, right] = await widths();
  assert.ok(left > initialLeft + 120 && right < initialRight - 120);
  await handle.press("ArrowLeft");
  await settle();
  assert.ok((await widths())[0] < left);
  await handle.dblclick();
  await settle();
  assert.ok(Math.abs((await widths())[0] - initialLeft) < 1);
  assert.equal(await page.evaluate(() => window.reads), beforeResize);
  console.log("PASS 分隔条悬停、拖动、键盘调节、复位，无额外目录读取", { initialLeft, left, right });
  assert.equal(await local.getByText(".hidden").count(), 0);
  await local.getByRole("button", { name: "显示隐藏文件" }).click();
  await file(local,".hidden").waitFor();
  await remote.getByRole("button", { name: "显示目录树" }).click();
  await remote.locator(".transfer-pane__tree").waitFor();
  await file(remote,"archive").dblclick();
  await remote.getByRole("button",{name:"incoming",exact:true}).click();
  await file(remote,"server.bin").waitFor();
  const reads = await page.evaluate(() => window.reads);
  await remote.getByRole("button",{name:"刷新"}).click();
  await page.waitForFunction(n => window.reads > n, reads);
  console.log("PASS 两侧读取、目录树、隐藏项、面包屑和刷新");
  await page.waitForFunction(() => document.querySelectorAll("tr[draggable=true]").length >= 4);
  await file(local,"local.csv").dragTo(file(remote,"archive"));
  assert.equal(await page.evaluate(() => window.requests.length), 1);
  await file(remote,"server.bin").dragTo(local.locator(".transfer-pane__list"), {targetPosition:{x:80,y:360}});
  await button("传输中心").click();
  await page.getByRole("dialog").waitFor();
  const checkTabs = async () => {
    await settle();
    const tabs = page.getByRole("tablist", {name:"传输状态"}).getByRole("tab");
    assert.equal(await tabs.count(), 6);
    assert.equal(await page.getByRole("button", {name:"更多传输状态"}).count(), 0);
    const positions = await tabs.evaluateAll(buttons => buttons.map(b => b.getBoundingClientRect().top));
    assert.equal(new Set(positions).size, 1);
    assert.ok(await page.getByRole("tab", {name:/失败/}).isVisible());
  };
  for (const scale of [1, 0.9, 0.8, 0.75, 1.25, 1.5, 1]) {
    await page.getByRole("dialog").evaluate((dialog, zoom) => { dialog.style.zoom = String(zoom); }, scale);
    await checkTabs();
  }
  console.log("PASS 连续缩放后失败页签保持同排可见");
  await status("queued").waitFor({timeout:5000});
  await page.waitForTimeout(300);
  await page.evaluate(() => window.advance());
  await page.getByText("50%", {exact:true}).waitFor();
  assert.match(await status("running").innerText(),/512KB.*1MB/s);
  assert.match(await status("running").innerText(),/B\/s/);
  await capture("center-dark");
  await button("全部暂停").click();
  await status("paused").waitFor();
  await status("held").waitFor();
  await button("全部继续").click();
  await status("running").waitFor();
  await button("关闭传输中心").click();
  await button("文件传输").click();
  await page.locator(".terminal-tab-view:not(.is-hidden)").waitFor();
  await page.evaluate(() => window.complete());
  await page.waitForFunction(() => window.requests.length === 2);
  await button("文件传输").click();
  await button("传输中心").click();
  await status("completed").waitFor();
  const [upload, download] = await page.evaluate(() => window.requests);
  assert.equal(upload.remotePath, "/srv/incoming/archive");
  assert.equal(upload.localRef, "ref:D:\\下载\\local.csv");
  assert.equal(upload.upload, true);
  assert.equal(download.upload, false);
  assert.equal(download.localRef, "ref:D:\\下载");
  assert.equal(download.remotePath, "/srv/incoming/server.bin");
  assert.equal(await page.evaluate(() => window.starts), 1);
  console.log("PASS 双向拖拽、目标目录、进度、速度、暂停恢复和切回终端后继续");
  await page.evaluate(() => window.setTheme("light"));
  await page.locator('html[data-theme="light"]').waitFor();
  await page.evaluate(() => Promise.all(document.getAnimations().filter(animation =>
    animation instanceof CSSTransition).map(animation => animation.finished.catch(() => {}))));
  await capture("center-light");
  await page.evaluate(() => window.complete());
  const completedDownload = status("completed").filter({hasText:"server.bin"});
  const completedUpload = status("completed").filter({hasText:"local.csv"});
  const folder = completedDownload.getByRole("button", {name:/打开对应文件夹/});
  await folder.waitFor();
  await checkTabs();
  assert.equal(await status("completed").locator(".lucide-circle-check").count(), 2);
  assert.equal(await status("completed").locator("time").count(), 2);
  assert.equal(await completedUpload.getByRole("button",{name:/打开对应文件夹/}).count(), 0);
  assert.doesNotMatch(await page.getByRole("dialog").innerText(), /平均|incoming|server \(1\)/);
  assert.match(await completedDownload.innerText(), /已完成.*用时.*\d+\.\d{3}s\s*\d\d-\d\d \d\d:\d\d:\d\d/);
  assert.ok(await button("全部取消").isDisabled());
  const visualState = () => page.evaluate(() => {
    const read = selector => {
      const el = document.querySelector(selector);
      const {color, backgroundColor, opacity, outlineStyle} = getComputedStyle(el);
      return {color, backgroundColor, opacity, outlineStyle};
    };
    return {
      theme: document.documentElement.dataset.theme,
      download: read(".transfer-row__direction[data-upload=false]"),
      upload: read(".transfer-row__direction[data-upload=true]"),
      selected: read(".transfer-center [role=tab][aria-selected=true]"),
      disabled: read(".transfer-center__summary button:disabled"),
    };
  });
  await capture("completed-light");
  const light = await visualState();
  assert.notEqual(light.download.color, light.upload.color);
  assert.notEqual(light.download.backgroundColor, light.upload.backgroundColor);
  console.log("Light", light);
  await completedDownload.hover();
  const details = page.locator(".transfer-details");
  await details.waitFor();
  assert.equal(await details.locator("dd").count(), 9);
  assert.equal(await details.locator("dd").nth(2).innerText(), "测试主机 · test@connected.test:22");
  assert.match(await details.innerText(), /D:\\下载\\server \(1\)\.bin/);
  assert.match(await details.innerText(), /\/srv\/incoming\/server\.bin/);
  await capture("details-light");
  assert.equal(await details.getAttribute("data-side"), "bottom");
  await folder.hover();
  await page.mouse.down();
  assert.ok(await folder.evaluate(node => node.matches(":active") && getComputedStyle(node).filter !== "none"));
  await page.mouse.up();
  assert.deepEqual(await page.evaluate(() => window.reveal), {entryRef:"ref:D:\\下载",openDirectory:true});
  await page.mouse.move(10,10);
  await details.waitFor({state:"hidden"});
  await page.evaluate(() => window.setTheme("system"));
  await page.locator('html[data-theme="dark"]').waitFor();
  await capture("completed-system");
  const dark = await visualState();
  assert.notEqual(dark.download.color, light.download.color);
  console.log("System", dark);
  await completedUpload.hover();
  await details.waitFor();
  assert.match(await details.innerText(), /\/srv\/incoming\/archive\/local\.csv/);
  assert.match(await details.innerText(), /D:\\下载\\local\.csv/);
  await capture("details-system");
  await page.mouse.move(10,10);
  await details.waitFor({state:"hidden"});
  await page.emulateMedia({colorScheme:"light"});
  await page.locator('html[data-theme="light"]').waitFor();
  await checkTabs();
  await button("关闭传输中心").click();
  await file(local,"local.csv").click();
  await button("上传").click();
  await button("传输中心").click();
  await status("running").waitFor();
  await page.evaluate(() => window.advance());
  await button("全部取消").click();
  await status("cancelled").waitFor();
  assert.equal(await status("failed").count(), 0);
  await capture("cancelled-system");
  await status("cancelled").hover();
  await details.waitFor();
  assert.match(await details.innerText(), /512KB \/ 1MB/);
  await page.mouse.move(10,10);
  await details.waitFor({state:"hidden"});
  await button("关闭传输中心").click();
  await file(local,"local.csv").click();
  await button("上传").click();
  await button("传输中心").click();
  await status("running").waitFor();
  await page.evaluate(() => window.fail());
  await status("failed").waitFor();
  await page.getByRole("tab",{name:/失败/}).click();
  await status("failed").waitFor();
  assert.equal(await status("completed").count(), 0);
  await capture("failed-light");
  await page.getByRole("tab",{name:/失败/}).press("ArrowLeft");
  await completedUpload.waitFor();
  assert.ok(await page.getByRole("tab",{name:/已结束/}).evaluate(el =>
    el.matches(":focus-visible") && getComputedStyle(el).outlineStyle !== "none"));
  await button("关闭传输中心").click();
  await file(remote,"server.bin").click();
  await remote.getByRole("button",{name:"下载",exact:true}).click();
  await button("传输中心").click();
  await status("running").waitFor();
  console.log("PASS 完成时间、双向详情、打开下载目录、取消和真实错误分组、六项页签");
  await page.getByRole("tab",{name:/已结束/}).click();
  await completedDownload.waitFor();
  await completedUpload.waitFor();
  assert.equal(await status("running").count(), 0);
  await page.getByRole("tab",{name:/全部/}).click();
  await status("running").waitFor();
  await page.getByRole("combobox",{name:"按方向筛选"}).click();
  await page.getByRole("option",{name:"下载"}).click();
  await page.getByRole("textbox",{name:"搜索文件名"}).fill("server");
  assert.equal(await page.locator(".transfer-row").count(), 2);
  await button("清空记录").click();
  await status("running").waitFor();
  await button("全部取消").click();
  await status("cancelled").waitFor();
  await button("清空记录").click();
  await page.getByText("暂无传输记录").waitFor();
  await capture("empty-light");
  await page.keyboard.press("Escape");
  await page.getByRole("dialog").waitFor({state:"hidden"});
  await capture("browser-light");
  await page.emulateMedia({colorScheme:"dark"});
  await page.evaluate(() => window.setTheme("system"));
  await page.locator('html[data-theme="dark"]').waitFor();
  assert.deepEqual(errors, []);
  console.log("PASS 状态过滤、搜索、取消、清空记录、Light / Dark / System");
} catch (error) {
  if (page) {
    console.log(await page.evaluate(() => ({ requests:window.requests, controls:window.controls,
      text:document.body.innerText, list:document.querySelector(".transfer-center__list")?.getBoundingClientRect().toJSON() })));
    if (process.env.TRANSFER_SCREENSHOTS) await page.screenshot({path:join(process.env.TRANSFER_SCREENSHOTS,"failure.png")});
  }
  throw error;
} finally {
  await browser?.close();
  await server?.close();
  if (!process.env.TRANSFER_VITE_CACHE) await rm(cacheDir, { recursive: true, force: true });
}
