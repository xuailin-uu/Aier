// Run with: pnpm --package=playwright@1.62.1 dlx -c "node scripts/verify-terminal-scroll.mjs"
// An optional first argument selects an existing Chromium executable.
import assert from "node:assert/strict";
import { existsSync } from "node:fs";
import { rm } from "node:fs/promises";
import { createBuildTempDir } from "./build-storage.mjs";
import { delimiter, dirname, join, resolve } from "node:path";
import { fileURLToPath, pathToFileURL } from "node:url";
import { createServer } from "vite";

const root = resolve(dirname(fileURLToPath(import.meta.url)), "..");
const playwrightEntry = (process.env.PATH ?? "")
  .split(delimiter)
  .map((directory) => join(directory, "..", "playwright", "index.mjs"))
  .find((candidate) => existsSync(candidate));
if (!playwrightEntry) throw new Error("Run through the pinned pnpm dlx command documented above.");
const { chromium } = await import(pathToFileURL(playwrightEntry).href);
const cacheDir = await createBuildTempDir("terminal-scroll-vite-");
const harness = `
import React, { useState } from 'react';
import { createRoot } from 'react-dom/client';
import { QueryClient, QueryClientProvider } from '@tanstack/react-query';
import { Terminal } from '@xterm/xterm';
import { mockIPC } from '@tauri-apps/api/mocks';
import { commands } from '/src/lib/ipc/bindings.ts';
import { MemoryRouter } from 'react-router-dom';
import { LocalTerminalPage } from '/src/features/local-terminal/LocalTerminalPage.tsx';
import { TerminalPane } from '/src/features/local-terminal/TerminalPane.tsx';
import { AiChatCompanionPanel } from '/src/features/ai-chat/AiChatCompanionPanel.tsx';
import { ResizableHandle, ResizablePanel, ResizablePanelGroup } from '/src/components/ui/Resizable.tsx';
import { toast } from 'sonner';
import '@fontsource-variable/jetbrains-mono/wght.css';
import '/src/styles/tokens.css';
import '/src/features/ai-chat/project-companion.css';
import '/src/styles/app.css';
import '@xterm/xterm/css/xterm.css';
mockIPC(() => null);
window.writePayloads = [];
window.acknowledgements = [];
window.renderEvents = 0;
window.hiddenRenders = 0;
window.inputs = [];
window.resizeRequests = [];
window.resizeErrors = [];
toast.error = title => window.resizeErrors.push(title);
window.endSession = () => window.channel.onmessage({
  type:'exited',taskId:'task',sessionId:'repro',sequence:++sequence,exitCode:0
});
window.records = [];
commands.listTerminalAssets = async () => ({status:'ok',data:{assets:[],revision:1}});
commands.saveTerminalWorkspace = async () => ({status:'ok',data:null});
commands.restoreTerminalWorkspace = async () => ({status:'ok',data:{
  schemaVersion:1,activeTabId:'local',fileTreeWidth:360,
  tabs:[{id:'local',title:'WSL fixture',customTitle:true,color:'none',splitRatio:50,activePaneId:'local-wsl',
    panes:[{id:'local-wsl',shellKind:'wslDefault',lastKnownCwd:null,terminalAssetId:null}]}],
}});
commands.listTerminalProfiles = async () => ({status:'ok',data:[{kind:'powerShell7',available:true},{kind:'wslDefault',available:true}]});
commands.listRecentTerminalCommands = async () => {
  if (window.failHistory) return {status:'error',error:{message:'fixture read failure'}};
  return {status:'ok',data:[...window.records,{id:'other',command:'dir',shellKind:'cmd',usedAt:'0'}]};
};
commands.recordTerminalCommand = async request => {
  window.records.unshift({...request,id:String(window.records.length),usedAt:'1'});
  return {status:'ok',data:{ok:true}};
};
let completeObservedWrite;
const originalOpen = Terminal.prototype.open;
const originalWrite = Terminal.prototype.write;
Terminal.prototype.open = function(host) {
  const result = originalOpen.call(this, host);
  if (host.classList.contains('terminal-pane__xterm')) {
    window.term = this;
    this.onRender(() => {
      window.renderEvents += 1;
      if (this.element?.hidden) window.hiddenRenders++;
    });
  }
  return result;
};
Terminal.prototype.write = function(data, callback) {
  if (this === window.term) window.writePayloads.push(data);
  return originalWrite.call(this, data, () => {
    callback?.();
    completeObservedWrite?.();
    completeObservedWrite = undefined;
  });
};
let sequence = 0;
commands.startTerminalSession = async (_request, channel) => {
  sequence = 0;
  window.channel = channel;
  window.sessionStart = _request;
  const sessionId = _request.paneId.startsWith('pane-') ? _request.paneId : 'repro';
  (window.starts ??= []).push(_request.paneId);
  queueMicrotask(() => channel.onmessage({
    type:'started', taskId:'task', sessionId, sequence:++sequence, cwd:null,
    rendererTraits:{windowsPty:{backend:'conpty',buildNumber:19045},reflowCursorLine:!_request.separateWslPrompt}
  }));
  if (_request.paneId === 'repro') await new Promise(resolve => { window.completeStart = resolve; });
  return {status:'ok',data:{sessionId,taskId:'task',capabilities:{commandBlocks:false,cwdTracking:false,exitCode:false,bracketedPaste:false},initialCwd:null}};
};
commands.acknowledgeTerminalOutput = async request => {
  window.acknowledgements.push(request.charCount);
  return {status:'ok',data:{ok:true}};
};
commands.resizeTerminalSession = async request => {
  window.resizeRequests.push(request);
  if (window.holdResize) await new Promise(resolve => { window.finishResize = resolve; });
  const code = window.resizeFailures?.shift();
  if (code) return {status:'error',error:{code,message:'fixture failure',retryable:false}};
  return {status:'ok',data:{ok:true}};
};
commands.closeTerminalSession = async () => ({status:'ok',data:{ok:true}});
commands.writeTerminalInput = async request => {
  (window.deliveries ??= []).push(request);
  window.inputs.push(request.data);
  return {status:'ok',data:{ok:true}};
};
window.shellState = (phase, command) => window.channel.onmessage({
  type:'shellState',taskId:'task',sessionId:'repro',sequence:++sequence,phase,command,cwd:null,exitCode:null
});
window.output = data => new Promise(resolve => {
  completeObservedWrite = resolve;
  window.channel.onmessage({type:'output',taskId:'task',sessionId:'repro',sequence:++sequence,data});
});
window.snapshot = () => ({
  bufferType:term.buffer.active.type,
  baseY:term.buffer.active.baseY,
  viewportY:term.buffer.active.viewportY,
  length:term.buffer.active.length,
  rows:term.rows,columns:term.cols,
  screen:Array.from({length:term.rows},(_,i)=>term.buffer.active.getLine(term.buffer.active.viewportY+i)?.translateToString(true)),
  writes:window.writePayloads.slice(),
  acknowledgements:window.acknowledgements.slice(),
  renderEvents:window.renderEvents,
  hidden:getComputedStyle(document.querySelector('.terminal-tab-view') ?? document.querySelector('.terminal-pane')).display === 'none'
});
function Harness() {
  const [visible, setVisible] = useState(true);
  const [project, setProject] = useState(false);
  const [shellKind, setShell] = useState("powerShell7");
  window.setShell = setShell;
  window.setTerminalVisible = setVisible;
  window.setProject = setProject;
  if (project === 'local') return React.createElement(MemoryRouter,
    {initialEntries:['/terminal/local']}, React.createElement(LocalTerminalPage));
  if (project) return React.createElement(ResizablePanelGroup,
    {className:'ai-chat-main__panels', 'data-view':'split', orientation:'horizontal'},
    React.createElement(ResizablePanel, {defaultSize:'62%',minSize:'28.25rem'}),
    React.createElement(ResizableHandle, {className:'ai-chat-workspace__divider'}),
    React.createElement(ResizablePanel, {defaultSize:'38%',minSize:'28.25rem'},
      React.createElement(AiChatCompanionPanel, {
        replyDraft:{dirty:false,dialog:null,leave:cb=>cb()},
        projectDraft:{dirty:false,dialog:null,leave:cb=>cb()},
        activeTabId:'project',visible,expanded:false,models:[],
        project:{id:'sample',projectDirectory:'D:/fixture'},
        tabs:[{kind:'projectTerminal',id:'project',title:'终端'}],
      })
    )
  );

  return React.createElement(TerminalPane,{
    pane:{id:'repro',shellKind,lastKnownCwd:null},
    active:visible,visible,onActivate(){},onCwdChange(){},onSessionReady(){}
  });
}
document.documentElement.dataset.theme = 'light';
const root = createRoot(document.getElementById('root'));
root.render(React.createElement(QueryClientProvider,{client:new QueryClient()},React.createElement(Harness)));
window.unmount = () => root.unmount();
`;
const server = await createServer({
  root,
  cacheDir,
  server: { port: 0, host: "127.0.0.1", strictPort: false },
  plugins: [{
    name: "terminal-repro",
    resolveId(id) { if (id === "virtual:terminal-repro") return "\0terminal-repro"; },
    load(id) { if (id === "\0terminal-repro") return harness; },
    configureServer(vite) {
      vite.middlewares.use("/terminal-repro", async (_request, response) => {
        response.setHeader("Content-Type", "text/html");
        response.end(await vite.transformIndexHtml(
          "/terminal-repro",
          '<html><body><div id="root" style="position:fixed;inset:0;display:grid;grid-template-columns:minmax(0,1fr);grid-template-rows:minmax(0,1fr)"></div><div id="toolbar" style="position:fixed;right:8px;top:8px"></div><script type="module" src="/@id/__x00__terminal-repro"></script></body></html>',
        ));
      });
    },
  }],
});

let browser;
let passed = 0;
try {
  await server.listen();
  browser = await chromium.launch({
    headless: true,
    ...(process.argv[2] ? { executablePath: process.argv[2] } : {}),
  });
  const page = await browser.newPage({ viewport: { width: 800, height: 320 } });
  const pageErrors = [];
  page.on("pageerror", (error) => pageErrors.push(error.message));
  await page.goto(new URL("terminal-repro", server.resolvedUrls.local[0]).href);
  await page.waitForFunction(() => window.channel && window.term?.rows < 24);
  await page.waitForTimeout(250);
  const state = () => page.evaluate(() => snapshot());
  const check = (name) => { passed += 1; console.log(`PASS ${name}`); };

  const initialColumns = (await state()).columns;
  await page.setViewportSize({ width: 430, height: 320 });
  await page.waitForFunction(cols => window.term.cols < cols, initialColumns);
  await page.evaluate(() => completeStart());
  await page.waitForFunction(() => window.resizeRequests.at(-1)?.columns === term.cols);
  check("an in-progress session start catches up with the final pane size");

  const narrow = (await state()).columns;
  const wrapped = "W".repeat(narrow);
  const narrowPayload = wrapped + "\r\n" + "tail\r\nseparate\r\n";
  await page.evaluate(data => output(data), narrowPayload);
  assert.deepEqual((await state()).screen.slice(0, 3), [wrapped, "tail", "separate"]);
  await page.setViewportSize({ width: 800, height: 320 });
  await page.waitForFunction(cols => term.cols === cols, initialColumns);
  assert.deepEqual((await state()).screen.slice(0, 2), [wrapped + "tail", "separate"]);
  assert.deepEqual((await state()).writes, [narrowPayload]);
  check("legacy ConPTY soft wraps rejoin while hard line breaks survive widening");

  const requests = await page.evaluate(() => {
    window.holdResize = true;
    return window.resizeRequests.length;
  });
  await page.setViewportSize({ width: 510, height: 320 });
  await page.waitForFunction(() => window.finishResize !== undefined);
  const mid = (await state()).columns;
  await page.setViewportSize({ width: 670, height: 320 });
  await page.waitForFunction(cols => term.cols > cols, mid);
  await page.setViewportSize({ width: 800, height: 320 });
  await page.waitForFunction(cols => term.cols === cols, initialColumns);
  assert.equal(await page.evaluate(() => window.resizeRequests.length), requests + 1);
  await page.evaluate(() => { window.holdResize = false; window.finishResize(); });
  await page.waitForFunction(() => window.resizeRequests.at(-1)?.columns === term.cols);
  assert.equal(await page.evaluate(() => window.resizeRequests.length), requests + 2);
  check("while resize is in flight only the final grid is sent next");

  const longOutput = Array.from({ length: 160 }, (_, index) => `plain-${index}\r\n`).join("");
  await page.evaluate((data) => output(data), longOutput);
  let view = await state();
  assert.deepEqual(view.writes, [narrowPayload, longOutput]);
  assert(view.baseY > 0);
  check("raw PTY payload is written exactly once and produces native scrollback");

  await page.mouse.move(200, 100);
  await page.mouse.wheel(0, -420);
  await page.waitForTimeout(100);
  view = await state();
  assert(view.viewportY < view.baseY);
  const pinnedViewport = view.viewportY;
  await page.evaluate(() => output("next\r\n"));
  assert.equal((await state()).viewportY, pinnedViewport);
  check("native wheel scrolling stays pinned while output continues");

  const writesBeforeResize = (await state()).writes.length;
  await page.setViewportSize({ width: 620, height: 360 });
  await page.waitForTimeout(180);
  assert.equal((await state()).writes.length, writesBeforeResize);
  check("resize reflows the buffer without replaying terminal data");

  const beforeHide = await page.evaluate(() => {
    window.beforeHideTerminal = term;
    term.refresh(0, term.rows - 1);
    setTerminalVisible(false);
    return { starts: starts.length, grid: resizeRequests.length, frames: hiddenRenders };
  });
  await page.waitForFunction(() => term.element.hidden);
  await page.waitForTimeout(150);
  const hiddenBefore = await state();
  assert.equal(hiddenBefore.hidden, true);
  const hiddenPayload = `${"隐藏输出😀".repeat(1_000)}\r\n`;
  await page.evaluate((data) => output(data), hiddenPayload);
  const hiddenAfter = await state();
  assert.equal(hiddenAfter.writes.at(-1), hiddenPayload);
  assert.equal(hiddenAfter.renderEvents, hiddenBefore.renderEvents);
  const written = hiddenAfter.writes.reduce((sum, chunk) => sum + chunk.length, 0);
  assert.equal(hiddenAfter.acknowledgements.reduce((sum, n) => sum + n, 0), Math.floor(written / 5_000) * 5_000);
  await page.evaluate(async () => {
    window.inputs.length = 0;
    window.dispatchEvent(new Event("resize"));
    await output("\x1b[?1049h\x1b[Halt\x1b[6n\x1b[31");
    await output("mR中\x1b[6n");
  });
  await page.waitForFunction(() => inputs.join("").endsWith("\x1b[1;7R"));
  await page.waitForTimeout(150);
  assert.deepEqual(await page.evaluate(() => ({
    starts: starts.length, grid: resizeRequests.length, frames: hiddenRenders,
  })), beforeHide);
  assert.equal(await page.evaluate(() => inputs.join("")), "\x1b[1;4R\x1b[1;7R");
  check("hidden xterm processes UTF-16 ACKs and split CSI without hidden frames or stale grid changes");

  await page.evaluate(() => setTerminalVisible(true));
  await page.waitForTimeout(180);
  const shown = await state();
  assert.equal(shown.hidden, false);
  assert(shown.renderEvents > hiddenAfter.renderEvents);
  assert.equal(shown.bufferType, "alternate");
  assert.equal(shown.screen[0], "altR中");
  assert.deepEqual(await page.evaluate(() => ({
    same: window.beforeHideTerminal === term, starts: starts.length, grid: resizeRequests.length, cursor: term.buffer.active.cursorX,
    fg: term.buffer.active.getLine(0).getCell(3).getFgColor(), replies: inputs.join(""),
  })), { same: true, starts: beforeHide.starts, grid: beforeHide.grid, cursor: 6, fg: 1, replies: "\x1b[1;4R\x1b[1;7R" });
  await page.evaluate(() => output("\x1b[?1049l"));
  assert.equal((await state()).bufferType, "normal");
  check("resume refreshes the same terminal without replaying input, output or device replies");

  await page.evaluate(() => output("\u001b[?1049hCodex alternate screen\r\n"));
  await page.evaluate(() => { window.inputs.length = 0; });
  assert.equal((await state()).bufferType, "alternate");
  await page.mouse.move(200, 100);
  await page.mouse.wheel(0, -20);
  await page.waitForTimeout(100);
  assert((await page.evaluate(() => window.inputs.join(""))).includes("\u001b[A"));
  await page.evaluate(() => { window.inputs.length = 0; });
  await page.mouse.wheel(0, 20);
  await page.waitForTimeout(100);
  assert((await page.evaluate(() => window.inputs.join(""))).includes("\u001b[B"));
  check("small smooth-wheel deltas reach a full-screen alternate-buffer TUI");
  await page.evaluate(() => output("\u001b[?1049l"));

  await page.evaluate(() => output("\u001b[?1049h\u001b[?1000h\u001b[?1006hCodex mouse screen\r\n"));
  await page.evaluate(() => { window.inputs.length = 0; });
  assert.equal((await state()).bufferType, "alternate");
  await page.mouse.move(200, 100);
  await page.mouse.wheel(0, -20);
  await page.waitForTimeout(100);
  assert((await page.evaluate(() => window.inputs.join(""))).includes("\u001b[<64;"));
  await page.evaluate(() => { window.inputs.length = 0; });
  await page.mouse.wheel(0, 20);
  await page.waitForTimeout(100);
  assert((await page.evaluate(() => window.inputs.join(""))).includes("\u001b[<65;"));
  check("small smooth-wheel deltas reach mouse-tracking TUI apps");
  await page.evaluate(() => output("\u001b[?1006l\u001b[?1000l\u001b[?1049l"));

  const history = page.getByRole("button", { name: "最近历史命令" });
  const commands = page.locator(".terminal-history-popover__list code");
  await page.evaluate(() => { window.failHistory = true; });
  await history.hover();
  await page.getByRole("alert").filter({ hasText: "历史命令读取失败" }).waitFor();
  await page.mouse.move(20, 200);
  await page.locator(".terminal-history-popover").waitFor({state:"hidden"});
  await page.evaluate(() => { window.failHistory = false; });
  await history.hover();
  await page.getByText("当前 Shell 暂无历史命令").waitFor();
  check("failed history reads are distinguished from empty history and recover on reopen");
  await page.evaluate(() => {
    shellState("running", "partial input");
    shellState("finished", "Get-Location");
  });
  await page.getByText("Get-Location", {exact:true}).waitFor();
  assert.deepEqual(await commands.allTextContents(), ["Get-Location"]);
  await page.evaluate(() => { window.inputs.length = 0; });
  await commands.first().click();
  await page.waitForFunction(() => window.inputs.length > 0);
  assert.equal(await page.evaluate(() => window.inputs.join("")), "Get-Location");
  check("open history updates only from confirmed PowerShell commands and inserts without execution");

  await page.setViewportSize({ width: 1400, height: 460 });
  await page.evaluate(() => setProject(true));
  await page.waitForFunction(() => window.sessionStart.paneId === "project");
  assert.equal(await page.evaluate(() => sessionStart.separateWslPrompt), false);
  await history.hover();
  await page.getByText("Get-Location", {exact:true}).waitFor();
  await page.evaluate(() => shellState("finished", "Get-Date"));
  await page.getByText("Get-Date", {exact:true}).waitFor();
  assert.deepEqual(await commands.allTextContents(), ["Get-Date", "Get-Location"]);
  await page.mouse.move(20, 200);
  await page.locator(".terminal-history-popover").waitFor({state:"hidden"});
  const divider = page.locator(".ai-chat-workspace__divider");
  const drag = async (distance, finish = true) => {
    const {x, y, height} = await divider.boundingBox();
    await page.mouse.move(x, y + height / 2);
    await page.mouse.down();
    await page.mouse.move(x + distance, y + height / 2, {steps:12});
    await page.waitForTimeout(150);
    if (finish) await page.mouse.up();
  };
  await page.evaluate(async () => {
    await output("same\r\nsame\r\n");
    window.projectTerm = term;
    window.resizeRequests.length = 0;
  });
  const original = await state();
  await drag(-240, false);
  const during = await state();
  const dragCalls = await page.evaluate(() => resizeRequests.length);
  await page.evaluate(() => output("live\r\n"));
  await page.mouse.up();
  await page.waitForFunction(cols => term.cols > cols && resizeRequests.at(-1)?.columns === term.cols, original.columns);
  assert.equal(dragCalls, 0, "no PTY resize while holding the project divider");
  assert.equal(during.columns, original.columns);
  assert.equal(await page.evaluate(() => resizeRequests.length), 1);
  assert.deepEqual((await state()).screen.slice(0, 3), ["same", "same", "live"]);
  assert(await page.evaluate(() => term === projectTerm));
  check("project divider freezes the grid through a pause, keeps live output and fits once on release");

  await page.evaluate(() => { window.resizeFailures = ["terminal.resize_failed"]; });
  await drag(120);
  await page.waitForFunction(() => resizeRequests.length >= 3);
  const recovery = await page.evaluate(() => resizeRequests.slice(1));
  assert.equal(recovery.length, 2);
  assert.deepEqual(recovery[0], recovery[1]);
  assert.deepEqual(await page.evaluate(() => resizeErrors), []);
  check("one transient ConPTY error retries only the final grid without reporting a false failure");

  await page.evaluate(() => { window.resizeFailures = ["terminal.resize_failed", "terminal.resize_failed"]; });
  await drag(-120);
  await page.waitForFunction(() => resizeErrors.length > 0);
  await page.waitForTimeout(160);
  assert.deepEqual(await page.evaluate(() => resizeErrors), ["终端尺寸同步失败"]);
  assert.equal(await page.evaluate(() => resizeRequests.length), 5);
  check("a persistent resize failure is reported once and is not retried indefinitely");

  await page.evaluate(async () => {
    window.resizeErrors.length = 0;
    window.resizeRequests.length = 0;
    await output(Array.from({length:240}, (_,i) => "drag-" + i + "\r\n").join(""));
  });
  const readHistory = () => page.evaluate(() => {
    const buffer = term.buffer.normal;
    return Array.from({length:buffer.length}, (_,i) => buffer.getLine(i).translateToString(true)).filter(Boolean);
  });
  const beforeDrags = await readHistory();
  for (const [index, distance] of [210, -210, 210, -210].entries()) {
    await drag(distance, false);
    assert.equal(await page.evaluate(() => resizeRequests.length), index);
    await page.mouse.up();
    await page.waitForFunction(count => resizeRequests.length === count && resizeRequests.at(-1).columns === term.cols, index + 1);
    assert.deepEqual(await readHistory(), beforeDrags);
  }
  assert.equal(await page.locator(".ai-project-terminal .xterm").count(), 1);
  assert(await page.evaluate(() => term === projectTerm));
  check("repeated long-buffer project drags keep one instance and preserve all rows in order");

  await page.evaluate(() => {
    window.holdResize = true;
    window.resizeRequests.length = 0;
    window.finishResize = undefined;
    window.resizeFailures = ["terminal.not_found"];
  });
  await drag(140);
  await page.waitForFunction(() => window.finishResize !== undefined);
  await page.evaluate(() => { endSession(); window.holdResize = false; finishResize(); });
  await drag(-140);
  await page.waitForTimeout(160);
  assert.equal(await page.evaluate(() => resizeRequests.length), 1);
  assert.deepEqual(await page.evaluate(() => resizeErrors), []);
  check("late resize failures and subsequent drags after exit never target the dead session");
  await page.evaluate(() => setProject(false));
  await page.waitForFunction(() => window.sessionStart.paneId === "repro");
  await page.evaluate(() => completeStart());
  await history.hover();
  await page.getByText("Get-Date", {exact:true}).waitFor();
  assert.deepEqual(await commands.allTextContents(), ["Get-Date", "Get-Location"]);
  check("the project sidebar and remounted terminal read the same persisted history");

  await page.mouse.move(20, 200);
  await page.locator(".terminal-history-popover").waitFor({state:"hidden"});
  await page.evaluate(() => setShell("cmd"));
  await page.waitForFunction(() => window.sessionStart.shellKind === "cmd");
  await page.evaluate(() => completeStart());
  await history.hover();
  await page.getByText("dir", {exact:true}).waitFor();
  await page.evaluate(() => {
    shellState("running", "echo first");
    shellState("finished", null);
    shellState("running", "echo second");
  });
  await page.getByText("echo second", {exact:true}).waitFor();
  assert.deepEqual(await commands.allTextContents(), ["echo second", "echo first", "dir"]);
  check("the toolbar follows its shell and updates consecutive CMD commands");

  await page.evaluate(() => {
    window.resizeRequests.length = 0;
    window.resizeFailures = ["terminal.closed"];
  });
  await page.setViewportSize({ width: 1050, height: 460 });
  await page.waitForFunction(() => resizeRequests.length > 0);
  await page.setViewportSize({ width: 1300, height: 460 });
  await page.waitForTimeout(160);
  assert.equal(await page.evaluate(() => resizeRequests.length), 1);
  assert.deepEqual(await page.evaluate(() => resizeErrors), []);
  check("a closed session response stops later resize calls even before the exit event");

  await page.evaluate(() => setShell("windowsPowerShell"));
  await page.waitForFunction(() => window.sessionStart.shellKind === "windowsPowerShell");
  const startupColumns = (await state()).columns;
  await page.evaluate(() => {
    window.resizeRequests.length = 0;
    endSession();
    completeStart();
  });
  await page.setViewportSize({ width: 850, height: 460 });
  await page.waitForFunction(cols => term.cols < cols, startupColumns);
  assert.equal(await page.evaluate(() => resizeRequests.length), 0);
  assert.deepEqual(await page.evaluate(() => resizeErrors), []);
  check("an exit before the start response cannot reconnect an expired session");

  await page.setViewportSize({ width: 1400, height: 445 });
  await page.evaluate(() => {
    localStorage.setItem("developer-toolbox.project-terminal", JSON.stringify({ version: 1, shell: "wsl" }));
    setProject(true);
  });
  await page.waitForFunction(() => sessionStart.paneId === "project" && sessionStart.shellKind === "wslDefault");
  assert.equal(await page.evaluate(() => sessionStart.separateWslPrompt), true);
  assert.equal(await page.evaluate(() => term.options.reflowCursorLine), false);
  const directory = "root@fixture:/mnt/d/1resourse/project1/other/本地测试/student_manager";
  const input = "# echo INPUT_UNIQUE";
  await page.evaluate(async ({ directory, input }) => {
    shellState("prompt", null);
    shellState("commandInput", null);
    await output("\x1b[?2004h" + directory + "\r\n" + input);
    window.projectTerm = term;
    resizeRequests.length = 0;
  }, { directory, input });
  check("the WSL project terminal requests a separate editable prompt");

  for (const [index, distance] of [-280, 312, -96, -200, 264].entries()) {
    await drag(distance, false);
    assert.equal(await page.evaluate(() => resizeRequests.length), index);
    await page.mouse.up();
    await page.waitForFunction(n => resizeRequests.length === n, index + 1);
    const layout = await page.evaluate(() => {
      const { width, height } = term.dimensions.css.cell;
      const el = term.element;
      const style = getComputedStyle(el);
      const { columns, rows } = resizeRequests.at(-1);
      return {
        grid: [term.cols, term.rows], sent: [columns, rows],
        measured: [
          Math.floor((el.clientWidth - parseFloat(style.paddingLeft) - parseFloat(style.paddingRight) - 6) / width),
          Math.floor((el.clientHeight - parseFloat(style.paddingTop) - parseFloat(style.paddingBottom)) / height),
        ],
      };
    });
    assert.deepEqual(layout.sent, layout.grid);
    assert.deepEqual(layout.grid, layout.measured);
    // ConPTY repaints from home, then Readline redraws only the editable row.
    const pathRows = Math.ceil((directory.length + 4) / layout.grid[0]);
    const paint = "\x1b[?25l\x1b[H" + directory + "\x1b[K\r\n" + input + "\x1b[K"
      + "\x1b[" + (pathRows + 1) + ";" + (input.length + 1) + "H\x1b[?25h\r" + input;
    const frame = await page.evaluate(async paint => {
      await output(paint);
      const b = term.buffer.normal;
      const lines = Array.from({length:b.length}, (_, i) => b.getLine(i).translateToString(true));
      return { text:lines.join(""), x:b.cursorX, y:b.cursorY, same:term === projectTerm };
    }, paint);
    assert.deepEqual(frame, { text: directory + input, x: input.length, y: pathRows, same: true });
  }
  assert.deepEqual(await page.evaluate(() => resizeErrors), []);
  check("WSL path, pending input, cursor and measured grid stay in sync across divider releases");

  const initialWidth = (await state()).columns;
  const pending = "# " + "x".repeat(initialWidth + 4);
  await page.evaluate(async pending => {
    term.reset();
    shellState("commandInput", null);
    // Old ConPTY can use a cursor move instead of LF at the wrap boundary.
    await output("\x1b[?2004h" + pending.slice(0, term.cols) + "\x1b[2;1H" + pending.slice(term.cols));
    resizeRequests.length = 0;
    inputs.length = 0;
  }, pending);
  for (const distance of [-242, 196, -108]) {
    const before = (await state()).columns;
    await drag(distance);
    await page.waitForFunction(cols => term.cols !== cols, before);
    await page.waitForFunction(n => term.buffer.normal.cursorX === n % term.cols, pending.length, {timeout:1200});
    assert.equal((await state()).screen.join(""), pending);
    assert.equal(await page.evaluate(() => resizeRequests.length), 0);
  }
  await page.evaluate(() => shellState("running", null));
  assert.equal(await page.evaluate(() => resizeRequests.length), 0);
  await page.evaluate(() => output("\x1b[?2004l\r\n"));
  await page.waitForFunction(() => resizeRequests.length === 1 && resizeRequests[0].columns === term.cols);
  await page.evaluate(() => shellState("prompt", null));
  assert.equal(await page.evaluate(() => resizeRequests.length), 1);
  assert.deepEqual(await page.evaluate(() => inputs), []);
  check("wrapped WSL input reflows locally until Readline finishes and synchronizes only the last grid");

  const action = page.locator(".terminal-pane__history-float button");
  const screen = page.locator(".ai-project-terminal .xterm-screen");
  const assertFloating = async () => {
    const button = await action.boundingBox();
    const grid = await screen.boundingBox();
    const surface = await page.locator(".ai-project-terminal .terminal-pane__surface").boundingBox();
    const padding = await page.locator(".ai-project-terminal .terminal-pane__xterm")
      .evaluate(el => parseFloat(getComputedStyle(el).paddingTop));
    assert.equal(grid.y, surface.y + padding);
    assert(button.y < grid.y + button.height && button.y + button.height > grid.y);
    assert(await action.evaluate(el => {
      const rect = el.getBoundingClientRect();
      return el.contains(document.elementFromPoint(rect.x + rect.width / 2, rect.y + rect.height / 2));
    }));
  };
  for (const [mode, scheme] of [["light","light"],["dark","dark"],["system","light"],["system","dark"]]) {
    await page.emulateMedia({colorScheme:scheme});
    await page.evaluate(mode => {
      const dark = window.matchMedia("(prefers-color-scheme: dark)").matches;
      document.documentElement.dataset.theme = mode === "system" ? (dark ? "dark" : "light") : mode;
    }, mode);
    await assertFloating();
    await action.hover();
    await assertFloating();
    await page.mouse.down();
    await assertFloating();
    await page.mouse.up();
    await page.mouse.move(10, 200);
    await page.keyboard.press("Tab");
    await action.focus();
    assert(await action.evaluate(el => el.matches(":focus-visible")));
    await assertFloating();
    await page.keyboard.press("Escape");
  }
  check("history action floats over the grid without reserving a row in light, dark and both system schemes");

  await page.evaluate(() => setProject("local"));
  await page.getByTitle("调整列", { exact: true }).click();
  await page.getByRole("menuitemcheckbox", { name: "Host" }).click();
  await page.keyboard.press("Escape");
  await page.getByTitle("WSL fixture", { exact: true }).click();
  await page.waitForFunction(() => sessionStart.paneId === "local-wsl");
  await page.waitForTimeout(250);
  assert.equal(await page.evaluate(() => sessionStart.separateWslPrompt), true);
  assert.equal(await page.evaluate(() => term.options.reflowCursorLine), false);
  const localScreen = page.locator(".terminal-workspace .xterm-screen");
  await localScreen.hover();
  await page.evaluate(async () => {
    await output("SHELL_BEFORE_AGENT\r\n".repeat(term.rows + 10));
    await output("\x1b[?1049h\x1b[?1000h\x1b[?1002h\x1b[?1003h\x1b[?1006h\x1b[HCodex session");
    inputs.length = 0;
  });
  await page.mouse.wheel(0, -120);
  await page.waitForFunction(() => inputs.join("").includes("\x1b[<64;"));
  assert.equal((await state()).bufferType, "alternate");
  assert((await state()).screen.includes("Codex session"));
  assert(!(await state()).screen.some(line => line.includes("SHELL_BEFORE_AGENT")));
  await page.mouse.wheel(0, 120);
  await page.waitForFunction(() => inputs.join("").includes("\x1b[<65;"));
  await page.evaluate(() => output("\x1b[?1006l\x1b[?1003l\x1b[?1002l\x1b[?1000l\x1b[?1049l"));
  assert.equal((await state()).bufferType, "normal");
  assert((await state()).screen.includes("SHELL_BEFORE_AGENT"));
  check("terminal page uses sidebar WSL handling and routes full-screen Codex scrolling to the PTY until exit");

  await page.setViewportSize({ width: 1500, height: 840 });
  const tools = page.locator(".terminal-tools");
  await page.waitForFunction(() => term.rows > 24);
  await page.context().grantPermissions(["clipboard-read", "clipboard-write"]);
  await page.evaluate(async () => {
    await output("\r\ncopy_sample");
    term.focus();
    term.select(0, term.buffer.active.baseY + term.buffer.active.cursorY, 11);
    inputs.length = 0;
  });
  await page.keyboard.press("Control+c");
  await page.waitForFunction(async () => (await navigator.clipboard.readText()) === "copy_sample");
  await page.evaluate(() => term.clearSelection());
  await page.keyboard.press("Control+c");
  await page.waitForFunction(() => inputs.join("") === "\x03");
  await page.keyboard.press("Control+v");
  await page.waitForFunction(() => inputs.length > 1);
  assert.deepEqual(await page.evaluate(() => inputs), ["\x03", "copy_sample"]);
  check("selected Ctrl+C copies without interrupt, bare Ctrl+C interrupts, Ctrl+V pastes once");
  await page.evaluate(() => shellState("running", "echo local-history"));
  await tools.getByTitle("历史命令").click();
  await page.locator(".terminal-history-body .terminal-history-popover__list").waitFor();
  await page.getByText("echo local-history", { exact: true }).click();
  await page.waitForFunction(() => inputs.at(-1) === "echo local-history");
  await tools.getByTitle("折叠面板").click();
  await tools.getByTitle("左右分屏").click();
  await page.waitForFunction(() => document.querySelectorAll(".terminal-tab-view .xterm-screen").length === 2);
  await tools.getByTitle("上下分屏").click();
  await tools.getByTitle("广播输入").click();
  await page.waitForFunction(() => document.querySelectorAll(".terminal-broadcast-list input").length === 3);
  assert.equal(await page.locator(".terminal-tab-view [role=separator]").count(), 2);
  await page.locator(".terminal-broadcast-list input").nth(0).check();
  await page.locator(".terminal-broadcast-list input").nth(2).check();
  await page.getByLabel("广播命令").fill("echo fixture");
  await page.getByRole("button", { name: /发送并执行/ }).click();
  await page.waitForFunction(() => inputs.filter(value => value === "echo fixture\r").length === 2);
  const destinations = await page.evaluate(() => deliveries.filter(r => r.data === "echo fixture\r").map(r => r.sessionId));
  assert.deepEqual(destinations.sort(), ["repro", await page.evaluate(() => starts.at(-1))].sort());
  await page.getByTitle("关闭分屏").first().click();
  await page.waitForFunction(() => document.querySelectorAll(".terminal-pane-slot").length === 2);
  assert.equal(await page.evaluate(() => starts.filter(id => id === "local-wsl" || id.startsWith("pane-")).length), 3);
  check("history drawer, mixed splits, broadcast to two of three sessions, close without restarting survivors");

  const firstPane = page.locator(".terminal-pane__xterm").first();
  await firstPane.click({ button: "right" });
  for (const name of ["向下分屏", "向右分屏", "文件传输", "断开连接"]) {
    await page.getByRole("menuitem", { name }).waitFor();
  }
  await page.getByRole("menuitem", { name: "断开连接" }).click();
  await page.waitForFunction(() => document.querySelectorAll(".terminal-broadcast-list input").length === 1);
  await firstPane.click({ button: "right" });
  await page.getByRole("menuitem", { name: "重新连接" }).click();
  await page.waitForFunction(() => document.querySelectorAll(".terminal-broadcast-list input").length === 2);
  assert.equal(await page.locator(".terminal-broadcast-list input:checked").count(), 1);
  check("context menu and disconnect/reconnect with explicit broadcast membership");

  await tools.getByTitle("折叠面板").click();
  const horizontal = page.locator('.terminal-tab-view [aria-orientation="horizontal"]');
  const handle = await horizontal.boundingBox();
  const beforeDrag = (await firstPane.boundingBox()).height;
  await page.mouse.move(handle.x + handle.width / 2, handle.y);
  await page.mouse.down();
  await page.mouse.move(handle.x + handle.width / 2, handle.y + 50, { steps: 5 });
  await page.mouse.up();
  await page.waitForFunction(previous => document.querySelector(".terminal-pane__xterm").getBoundingClientRect().height > previous + 40, beforeDrag);
  await page.getByRole("button", { name: "资产列表", exact: true }).click();
  await page.getByTitle("调整列", { exact: true }).click();
  assert.equal(await page.getByRole("menuitemcheckbox", { name: "Host" }).getAttribute("aria-checked"), "false");
  check("horizontal divider resizes panes and asset column preferences survive tab changes");

  await page.evaluate(() => unmount());
  assert.deepEqual(pageErrors, []);
  console.log(JSON.stringify({ passed, failed: 0, pageErrors }));
} finally {
  await browser?.close();
  await server.close();
  await rm(cacheDir, { recursive: true, force: true });
}
