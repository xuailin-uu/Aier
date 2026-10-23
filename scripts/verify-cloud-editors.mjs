// Run through the project's pinned pnpm: pnpm --package=playwright@1.62.1 dlx -c "node scripts/verify-cloud-editors.mjs"
// This risk-specific probe uses a separate port and never accesses application data.
import assert from "node:assert/strict";
import { existsSync } from "node:fs";
import { mkdtemp, rm } from "node:fs/promises";
import { tmpdir } from "node:os";
import { delimiter, dirname, join, resolve } from "node:path";
import { fileURLToPath, pathToFileURL } from "node:url";
import { createServer } from "vite";

const root = resolve(dirname(fileURLToPath(import.meta.url)), "..");
const entry = (process.env.PATH ?? "").split(delimiter)
  .map((directory) => join(directory, "..", "playwright", "index.mjs")).find(existsSync);
if (!entry) throw new Error("Use the pinned pnpm dlx runner documented above.");
const { chromium } = await import(pathToFileURL(entry).href);
const cacheDir = await mkdtemp(join(tmpdir(), "cloud-editors-vite-"));
const harness = `
import React from 'react';
import { createRoot } from 'react-dom/client';
import { flushSync } from 'react-dom';
import { loadBoardEditor, loadSheetEditor } from '/src/features/cloud-documents/editors.ts';
import { TextCodeEditor } from '/src/components/editors/index.ts';
import '/src/styles/tokens.css';
import '/src/styles/app.css';
let root, handle, value, ready=false, generation=0, dirty=0;
window.probe = {
  async mount(kind, initial, dark=false) {
    await this.unmount();
    document.documentElement.dataset.theme=dark?'dark':'light';
    ready=false; handle=null; value=initial; dirty=0;
    const mine=++generation;
    const ref=v=>{ if(mine===generation) handle=v; };
    const onReady=v=>{ if(mine===generation) ready=v; };
    const onDirty=()=>{ if(mine===generation) dirty++; };
    let component, props;
    if(kind==='board') {
      component=(await loadBoardEditor()).DrawnixEditor;
      props={ref,initialSnapshot:initial,dark,onDirty,onReady};
    } else if(kind==='sheet') {
      component=(await loadSheetEditor()).UniverEditor;
      props={ref,initialSnapshot:initial,dark,onDirty,onReady};
    } else if(kind==='markdown') {
      component=(await import('/src/features/quick-drafts/markdown.ts')).WangMarkdownEditor;
      props={ref,value:initial,disabled:false,onChange:v=>{value=v;onDirty();}};
    } else {
      component=TextCodeEditor;
      props={ref,fileName:'unknown.custom',ariaLabel:'文本验证',initialValue:initial,onChange:v=>{value=v;onDirty();},onSave(){},onReadyChange:onReady};
    }
    root=createRoot(document.getElementById('root'));
    flushSync(()=>root.render(React.createElement(React.StrictMode,null,React.createElement(component,props))));
    if(kind==='markdown') ready=!!handle;
  },
  async unmount() {
    if(root){root.unmount();root=null;}
    await new Promise(resolve=>setTimeout(resolve,0));
    ready=false;handle=null;
  },
  state(){return {ready,dirty,containers:document.querySelectorAll('.cloud-editor__univer-container').length};},
  snapshot(){return handle?.snapshot?.() ?? handle?.flush?.() ?? value;},
};
`;
const server = await createServer({
  root, cacheDir,
  optimizeDeps: { include: ["@drawnix/drawnix", "@plait/core", "@univerjs/presets", "@univerjs/preset-sheets-core", "@univerjs/preset-sheets-core/locales/zh-CN"] },
  server: { port: 1423, host: "127.0.0.1", strictPort: true },
  plugins: [{
    name: "cloud-editor-probe",
    resolveId(id) { if (id === "virtual:cloud-probe") return "\0cloud-probe"; },
    load(id) { if (id === "\0cloud-probe") return harness; },
    configureServer(vite) {
      vite.middlewares.use("/cloud-probe", async (_request, response) => {
        response.setHeader("Content-Type", "text/html");
        response.end(await vite.transformIndexHtml("/cloud-probe",
          '<html><head><meta charset="utf-8"></head><body><div id="root" style="position:fixed;inset:0"></div><script type="module" src="/@id/__x00__cloud-probe"></script></body></html>'));
      });
    },
  }],
});
let browser;
let passed = 0;
const errors = [];
const check = (label) => { passed++; console.log(`PASS ${label}`); };
try {
  await server.listen();
  browser = await chromium.launch({ headless: true, ...(process.argv[2] ? { executablePath: process.argv[2] } : {}) });
  const page = await browser.newPage({ viewport: { width: 1280, height: 720 } });
  page.on("pageerror", (error) => { errors.push(error.message); console.error("PAGE ERROR", error.message); });
  await page.goto("http://127.0.0.1:1423/cloud-probe");
  await page.waitForFunction(() => !!window.probe);
  async function mount(kind, initial, dark = false) {
    await page.evaluate(([k, v, d]) => window.probe.mount(k, v, d), [kind, initial, dark]);
    await page.waitForFunction(() => window.probe.state().ready, { timeout: 30_000 });
    if (kind === "sheet") {
      await page.waitForFunction(() => [...document.querySelectorAll('.cloud-editor--sheet canvas')].some(canvas => canvas.clientHeight > 100));
    }
  }
  await mount("text", "原文\nsecond");
  await page.locator(".cm-content").click();
  await page.keyboard.press("Control+End");
  await page.keyboard.insertText(" changed");
  const text = await page.evaluate(() => window.probe.snapshot());
  assert.equal(text, "原文\nsecond changed");
  await mount("text", text, true);
  assert.equal(await page.evaluate(() => window.probe.snapshot()), text);
  check("CodeMirror arbitrary extension edit and restore");

  await mount("markdown", "# 云文档\n\n原文");
  const markdownArea = page.locator('[data-slate-editor]');
  await markdownArea.waitFor();
  await markdownArea.click();
  await page.keyboard.press("Control+End");
  await page.keyboard.insertText(" 新内容");
  const markdown = await page.evaluate(() => window.probe.snapshot());
  assert.match(markdown, /新内容/);
  await mount("markdown", markdown, true);
  await page.locator('[data-slate-editor]').waitFor();
  assert.match(await page.evaluate(() => window.probe.snapshot()), /新内容/);
  check("existing wangEditor edit and restore after Drawnix dependency isolation");

  const board = { type: "drawnix", version: 1, source: "web", viewport: { zoom: 1 }, elements: [
    { id: "rectangle", type: "geometry", shape: "rectangle", angle: 0, points: [[160, 160], [340, 240]], text: { children: [{ text: "画板内容" }] } },
    { id: "image", type: "image", angle: 0, points: [[420, 160], [452, 192]], url: "data:image/png;base64,iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAQAAAC1HAwCAAAAC0lEQVR42mP8/x8AAwMCAO+aV1cAAAAASUVORK5CYII=" },
  ] };
  await mount("board", board);
  assert.equal((await page.evaluate(() => window.probe.snapshot())).elements.length, 2);
  await page.locator('button[title^="画笔"],button[aria-label^="画笔"]').click();
  await page.mouse.move(600, 400);
  await page.mouse.down();
  await page.mouse.move(680, 450, { steps: 8 });
  await page.mouse.up();
  await page.waitForFunction(() => window.probe.snapshot().elements.length > 2);
  await page.locator('button[title^="箭头"],button[aria-label^="箭头"]').click();
  await page.mouse.move(600, 500);
  await page.mouse.down();
  await page.mouse.move(800, 540, { steps: 8 });
  await page.mouse.up();
  await page.waitForFunction(() => window.probe.snapshot().elements.length > 3);
  const boardSaved = await page.evaluate(() => window.probe.snapshot());
  await mount("board", boardSaved, true);
  assert.deepEqual((await page.evaluate(() => window.probe.snapshot())).elements, boardSaved.elements);
  check("Drawnix freehand/arrow edit and restore preserves geometry and image");

  const workbook = { id: "probe-workbook", name: "测试表格", styles: { bold: { bl: 1 } }, sheetOrder: ["sheet1", "sheet2"], sheets: {
    sheet1: { id: "sheet1", name: "数据", rowCount: 100, columnCount: 20, mergeData: [{startRow:2,endRow:2,startColumn:0,endColumn:1}], cellData: { 0: { 0: { v: 10, s: "bold" }, 1: { v: 20 }, 2: { f: "=SUM(A1:B1)" } } } },
    sheet2: { id: "sheet2", name: "说明", rowCount: 100, columnCount: 20, cellData: { 0: { 0: { v: "中文" } } } },
  } };
  await mount("sheet", workbook);
  await page.mouse.click(90, 136);
  await page.keyboard.type("42");
  await page.keyboard.press("Enter");
  await page.waitForFunction(() => window.probe.snapshot().sheets.sheet1.cellData[0][0].v === 42);
  const saved = await page.evaluate(() => window.probe.snapshot());
  assert.equal(saved.sheets.sheet1.cellData[0][2].f, "=SUM(A1:B1)");
  assert.equal(saved.sheetOrder.length, 2);
  assert.equal(saved.sheets.sheet1.cellData[0][0].v, 42);
  assert.equal(saved.styles.bold.bl, 1);
  assert.equal(saved.sheets.sheet1.mergeData.length, 1);
  await mount("sheet", saved, true);
  assert.equal((await page.evaluate(() => window.probe.snapshot())).sheets.sheet2.cellData[0][0].v, "中文");
  assert.equal((await page.evaluate(() => window.probe.snapshot())).sheets.sheet1.cellData[0][0].v, 42);
  check("Univer cell edit and restore preserves formula, style, merge and multiple sheets");

  for (let index = 0; index < 20; index++) {
    await mount(index % 2 ? "board" : "sheet", index % 2 ? board : workbook, index % 3 === 0);
    assert.equal(await page.locator(".cloud-editor").count(), 1);
    if (index % 2 === 0) assert.equal((await page.evaluate(() => window.probe.state())).containers, 1);
  }
  check("20 StrictMode mount/switch cycles own exactly one editor container");
  await page.evaluate(() => window.probe.unmount());
  assert.equal(await page.locator("#root > *").count(), 0);
  assert.deepEqual(errors, []);
  check("unmount removes all editor DOM without uncaught exceptions");
  console.log(JSON.stringify({ passed, failed: 0, environment: "WSL Chromium; Windows WebView2 pending" }));
} finally {
  await browser?.close();
  await server.close();
  await rm(cacheDir, { recursive: true, force: true });
}
