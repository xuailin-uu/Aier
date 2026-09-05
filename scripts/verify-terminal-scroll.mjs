// Run with: pnpm --package=playwright@1.62.1 dlx -c "node scripts/verify-terminal-scroll.mjs"
// An optional first argument selects an existing Chromium executable.
import assert from "node:assert/strict";
import { existsSync } from "node:fs";
import { mkdtemp, rm } from "node:fs/promises";
import { tmpdir } from "node:os";
import { delimiter, dirname, join, resolve } from "node:path";
import { fileURLToPath, pathToFileURL } from "node:url";
import { createServer } from "vite";

const root = resolve(dirname(fileURLToPath(import.meta.url)), "..");
const playwrightEntry = (process.env.PATH ?? "").split(delimiter)
  .map((directory) => join(directory, "..", "playwright", "index.mjs"))
  .find((candidate) => existsSync(candidate));
if (!playwrightEntry) throw new Error("Run through the pinned pnpm dlx command documented above.");
const { chromium } = await import(pathToFileURL(playwrightEntry).href);
const cacheDir = await mkdtemp(join(tmpdir(), "terminal-scroll-vite-"));
const harness = `
import React from 'react';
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
const open = Terminal.prototype.open;
window.terminalOpenCount = 0;
Terminal.prototype.open = function(host) {
  window.terminalOpenCount += 1;
  if (host.classList.contains('terminal-pane__xterm')) window.term = this;
  return open.call(this, host);
};
window.inputs = [];
commands.startTerminalSession = async (request, channel) => { window.channel = channel; return {status:'ok',data:{sessionId:'repro',capabilities:{commandBlocks:false,cwdTracking:false,exitCode:false,bracketedPaste:false},initialCwd:null}}; };
commands.resizeTerminalSession = commands.closeTerminalSession = async () => ({status:'ok',data:{}});
commands.writeTerminalInput = async request => { window.inputs.push(request.data); return {status:'ok',data:{}}; };
let sequence = 0;
window.output = async data => {
  window.channel.onmessage({type:'output',sessionId:'repro',sequence:++sequence,data});
  await Promise.resolve();
  await new Promise(resolve => window.term.write('',resolve));
  await Promise.resolve();
  await new Promise(resolve => window.term.write('',resolve));
};
window.snapshot = () => {
  const firstViewportCell = term.buffer.active.getLine(term.buffer.active.viewportY)?.getCell(0);
  return {
    type:term.buffer.active.type,
    baseY:term.buffer.active.baseY,
    viewportY:term.buffer.active.viewportY,
    cursorX:term.buffer.active.cursorX,
    cursorY:term.buffer.active.cursorY,
    bracketedPasteMode:term.modes.bracketedPasteMode,
    rows:term.rows,
    screen:Array.from({length:term.rows},(_,i)=>term.buffer.active.getLine(term.buffer.active.viewportY+i)?.translateToString(true)),
    viewportStyle:firstViewportCell ? {bold:Boolean(firstViewportCell.isBold()),fg:firstViewportCell.getFgColor()} : undefined,
    terminalOpenCount:window.terminalOpenCount,
    overlayCount:document.querySelectorAll('.terminal-screen-history').length,
    inputs:window.inputs.slice()
  };
};
document.documentElement.dataset.theme = 'light';
const root = createRoot(document.getElementById('root'));
root.render(React.createElement(QueryClientProvider,{client:new QueryClient()},React.createElement(TerminalPane,{pane:{id:'repro',shellKind:'powerShell7',lastKnownCwd:null},active:true,visible:true,recentCommands:[],onActivate(){},onCwdChange(){},onSessionReady(){}})));
window.unmount = () => root.unmount();
`;
const server = await createServer({root,cacheDir,server:{port:1421,host:'127.0.0.1',strictPort:true},plugins:[{name:'terminal-repro',resolveId(id){if(id==='virtual:terminal-repro')return '\0terminal-repro';},load(id){if(id==='\0terminal-repro')return harness;},configureServer(server){server.middlewares.use('/terminal-repro',async(req,res)=>{res.setHeader('Content-Type','text/html');res.end(await server.transformIndexHtml('/terminal-repro','<html><body><div id="root" style="position:fixed;inset:0;display:flex"></div><script type="module" src="/@id/__x00__terminal-repro"></script></body></html>'));});}}]});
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
  const reset = async () => {
    await page.goto("http://127.0.0.1:1421/terminal-repro");
    await page.waitForFunction(() => window.channel && window.term?.rows < 24);
    await page.waitForTimeout(250);
  };
  const wheel = async (delta = -120) => {
    await page.mouse.move(200, 100);
    await page.mouse.wheel(0, delta);
    await page.waitForTimeout(150);
  };
  const state = () => page.evaluate(() => snapshot());
  const check = (name) => { passed += 1; console.log(`PASS ${name}`); };

  await reset();
  let view = await state();
  assert.equal(view.terminalOpenCount, 1);
  assert.equal(view.overlayCount, 0);
  check("TerminalPane mounts one native xterm surface with no history overlay");

  await page.evaluate(() => output(Array.from({ length: 100 }, (_, i) => `plain-${i}\r\n`).join("")));
  await wheel();
  view = await state();
  assert(view.viewportY < view.baseY);
  const viewport = view.viewportY;
  await page.evaluate(() => output("next\r\n"));
  assert.equal((await state()).viewportY, viewport);
  check("ordinary long output scrolls and stays pinned during further output");

  for (const prefix of ["\x1b[H", "\x1b[2J\x1b[3J\x1b[H", "\x1b[H\x1b[0J"]) {
    await reset();
    await page.evaluate(async (prefix) => {
      await output("\x1b[?2004h");
      for (let start = 0; start < 80; start += 1) {
        const frame = Array.from({ length: term.rows }, (_, i) => `stream-${start + i}`).join("\r\n");
        await output(prefix + frame);
        await new Promise((resolve) => setTimeout(resolve, 12));
      }
    }, prefix);
    await wheel();
    view = await state();
    assert(view.baseY > 0);
    assert(view.viewportY < view.baseY);
    assert(Number(view.screen[0]?.split("-")[1]) < 79);
    assert.equal(view.overlayCount, 0);
    assert.equal(view.bracketedPasteMode, true);
    assert.deepEqual(view.inputs, []);
    check(`streaming repaint enters native scrollback ${JSON.stringify(prefix)}`);

    const pinned = view.screen.join("\n");
    const pinnedViewport = view.viewportY;
    await page.evaluate(async (prefix) => {
      for (let start = 80; start < 90; start += 1) {
        await output(prefix + Array.from({ length: term.rows }, (_, i) => `stream-${start + i}`).join("\r\n"));
      }
      await output("\x1b[6n");
    }, prefix);
    await page.waitForTimeout(150);
    view = await state();
    assert.equal(view.viewportY, pinnedViewport);
    assert.equal(view.screen.join("\n"), pinned);
    const cursorReply = view.inputs.findLast((value) => /^\x1b\[\d+;\d+R$/.test(value));
    assert.equal(cursorReply, `\x1b[${view.cursorY + 1};${view.cursorX + 1}R`);
    assert.equal(view.bracketedPasteMode, true);
    check("continued redraw preserves the viewport, cursor reply, and terminal modes");
    await page.evaluate(() => term.scrollToTop());
    assert.match((await state()).screen.join("\n"), /^stream-0\n/);
    await page.evaluate(() => term.scrollToBottom());
    view = await state();
    assert.equal(view.viewportY, view.baseY);
    check("native scrollback reaches the first line and returns to live output");
  }

  await reset();
  await page.evaluate(() => output(Array.from({ length: 80 }, (_, start) =>
    "\x1b[H" + Array.from({ length: term.rows }, (_, i) => `batch-${start + i}`).join("\r\n")
  ).join("")));
  await wheel();
  view = await state();
  assert(view.baseY > 0);
  assert(Number(view.screen[0]?.split("-")[1]) < 79);
  check("multiple frames in one IPC write remain in native scrollback");

  await reset();
  await page.evaluate(async () => {
    for (let start = 0; start < 40; start += 1) {
      const lines = Array.from({ length: term.rows }, (_, i) => `split-${start + i}`);
      await output("\x1b[H" + lines.slice(0, 8).join("\r\n") + "\r\n");
      await output(lines.slice(8).join("\r\n"));
    }
  });
  await page.evaluate(() => term.scrollToTop());
  assert.match((await state()).screen.join("\n"), /^split-0\n/);
  check("IPC chunks ending halfway through a frame retain its earliest lines");

  await reset();
  await page.evaluate(async () => {
    for (let start = 0; start < 40; start += 1) {
      const lines = Array.from({ length: term.rows }, (_, i) =>
        `\x1b[1;36mstyled-${start + i}\x1b[0m`
      );
      await output("\x1b[H" + lines.join("\r\n"));
    }
  });
  await page.evaluate(() => term.scrollToTop());
  view = await state();
  assert.match(view.screen.join("\n"), /^styled-0\n/);
  assert.deepEqual(view.viewportStyle, { bold: true, fg: 6 });
  check("native scrollback preserves ANSI color and bold style");
  await page.evaluate(() => { document.documentElement.dataset.theme = "dark"; });
  await page.waitForTimeout(50);
  view = await state();
  assert.match(view.screen.join("\n"), /^styled-0\n/);
  assert.deepEqual(view.viewportStyle, { bold: true, fg: 6 });
  assert.equal(view.overlayCount, 0);
  check("native scrollback keeps ANSI style and content after a dark-theme update");
  if (process.env.TERMINAL_SCROLL_SCREENSHOT) {
    await page.screenshot({ path: process.env.TERMINAL_SCROLL_SCREENSHOT });
  }

  await page.evaluate(() => unmount());
  assert.deepEqual(pageErrors, []);
  console.log(JSON.stringify({ passed, failed: 0, pageErrors }));
} finally {
  await browser?.close();
  await server.close();
  await rm(cacheDir, { recursive: true, force: true });
}
