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
import { TerminalPane } from '/src/features/local-terminal/TerminalPane.tsx';
import '/src/styles/tokens.css';
import '/src/styles/app.css';
import '@xterm/xterm/css/xterm.css';
mockIPC(() => null);
window.writePayloads = [];
window.acknowledgements = [];
window.renderEvents = 0;
window.inputs = [];
let completeObservedWrite;
const originalOpen = Terminal.prototype.open;
const originalWrite = Terminal.prototype.write;
Terminal.prototype.open = function(host) {
  const result = originalOpen.call(this, host);
  if (host.classList.contains('terminal-pane__xterm')) {
    window.term = this;
    this.onRender(() => { window.renderEvents += 1; });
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
  window.channel = channel;
  queueMicrotask(() => channel.onmessage({
    type:'started', taskId:'task', sessionId:'repro', sequence:++sequence, cwd:null,
    rendererTraits:{windowsPty:{backend:'conpty',buildNumber:22631},reflowCursorLine:false}
  }));
  return {status:'ok',data:{sessionId:'repro',taskId:'task',capabilities:{commandBlocks:false,cwdTracking:false,exitCode:false,bracketedPaste:false},initialCwd:null}};
};
commands.acknowledgeTerminalOutput = async request => {
  window.acknowledgements.push(request.charCount);
  return {status:'ok',data:{ok:true}};
};
commands.resizeTerminalSession = commands.closeTerminalSession = async () => ({status:'ok',data:{ok:true}});
commands.writeTerminalInput = async request => {
  window.inputs.push(request.data);
  return {status:'ok',data:{ok:true}};
};
window.output = data => new Promise(resolve => {
  completeObservedWrite = resolve;
  window.channel.onmessage({type:'output',taskId:'task',sessionId:'repro',sequence:++sequence,data});
});
window.snapshot = () => ({
  bufferType:term.buffer.active.type,
  baseY:term.buffer.active.baseY,
  viewportY:term.buffer.active.viewportY,
  length:term.buffer.active.length,
  rows:term.rows,
  screen:Array.from({length:term.rows},(_,i)=>term.buffer.active.getLine(term.buffer.active.viewportY+i)?.translateToString(true)),
  writes:window.writePayloads.slice(),
  acknowledgements:window.acknowledgements.slice(),
  renderEvents:window.renderEvents,
  hidden:getComputedStyle(document.querySelector('.terminal-tab-view') ?? document.querySelector('.terminal-pane')).display === 'none'
});
function Harness() {
  const [visible, setVisible] = useState(true);
  window.setTerminalVisible = setVisible;
  return React.createElement(TerminalPane,{pane:{id:'repro',shellKind:'powerShell7',lastKnownCwd:null},active:visible,visible,recentCommands:[],onActivate(){},onCwdChange(){},onSessionReady(){}});
}
document.documentElement.dataset.theme = 'light';
const root = createRoot(document.getElementById('root'));
root.render(React.createElement(QueryClientProvider,{client:new QueryClient()},React.createElement(Harness)));
window.unmount = () => root.unmount();
`;
const server = await createServer({
  root,
  cacheDir,
  server: { port: 1421, host: "127.0.0.1", strictPort: true },
  plugins: [{
    name: "terminal-repro",
    resolveId(id) { if (id === "virtual:terminal-repro") return "\0terminal-repro"; },
    load(id) { if (id === "\0terminal-repro") return harness; },
    configureServer(vite) {
      vite.middlewares.use("/terminal-repro", async (_request, response) => {
        response.setHeader("Content-Type", "text/html");
        response.end(await vite.transformIndexHtml(
          "/terminal-repro",
          '<html><body><div id="root" style="position:fixed;inset:0;display:flex"></div><script type="module" src="/@id/__x00__terminal-repro"></script></body></html>',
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
  await page.goto("http://127.0.0.1:1421/terminal-repro");
  await page.waitForFunction(() => window.channel && window.term?.rows < 24);
  await page.waitForTimeout(250);
  const state = () => page.evaluate(() => snapshot());
  const check = (name) => { passed += 1; console.log(`PASS ${name}`); };

  const longOutput = Array.from({ length: 160 }, (_, index) => `plain-${index}\r\n`).join("");
  await page.evaluate((data) => output(data), longOutput);
  let view = await state();
  assert.deepEqual(view.writes, [longOutput]);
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

  await page.evaluate(() => setTerminalVisible(false));
  await page.waitForTimeout(150);
  const hiddenBefore = await state();
  assert.equal(hiddenBefore.hidden, true);
  const hiddenPayload = `${"隐藏输出😀".repeat(1_000)}\r\n`;
  await page.evaluate((data) => output(data), hiddenPayload);
  const hiddenAfter = await state();
  assert.equal(hiddenAfter.writes.at(-1), hiddenPayload);
  assert.equal(hiddenAfter.renderEvents, hiddenBefore.renderEvents);
  assert(hiddenAfter.acknowledgements.some((value) => value >= 5_000));
  check("hidden terminal parses and acknowledges output without pixel render events");

  await page.evaluate(() => setTerminalVisible(true));
  await page.waitForTimeout(180);
  const shown = await state();
  assert.equal(shown.hidden, false);
  assert(shown.renderEvents > hiddenAfter.renderEvents);
  check("showing a kept-alive terminal refreshes its latest viewport");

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

  await page.evaluate(() => unmount());
  assert.deepEqual(pageErrors, []);
  console.log(JSON.stringify({ passed, failed: 0, pageErrors }));
} finally {
  await browser?.close();
  await server.close();
  await rm(cacheDir, { recursive: true, force: true });
}
