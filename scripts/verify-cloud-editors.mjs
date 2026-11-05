// Run through the project's pinned pnpm: pnpm --package=playwright@1.62.1 dlx -c "node scripts/verify-cloud-editors.mjs"
// This risk-specific probe uses a separate port and never accesses application data.
import assert from "node:assert/strict";
import { existsSync } from "node:fs";
import { mkdir, rm, writeFile } from "node:fs/promises";
import { createBuildTempDir } from "./build-storage.mjs";
import { delimiter, dirname, join, resolve } from "node:path";
import { fileURLToPath, pathToFileURL } from "node:url";
import { createServer } from "vite";

const root = resolve(dirname(fileURLToPath(import.meta.url)), "..");
const entry = (process.env.PATH ?? "").split(delimiter)
  .map((directory) => join(directory, "..", "playwright", "index.mjs")).find(existsSync);
if (!entry) throw new Error("Use the pinned pnpm dlx runner documented above.");
const { chromium } = await import(pathToFileURL(entry).href);
const cacheDir = await createBuildTempDir("cloud-editors-vite-");
const harness = `
import React from 'react';
import { createRoot } from 'react-dom/client';
import { flushSync } from 'react-dom';
import { loadBoardEditor, loadSheetEditor } from '/src/features/cloud-documents/editors.ts';
import { TextCodeEditor } from '/src/components/editors/index.ts';
import '/src/styles/tokens.css';
import '/src/styles/app.css';
let root, handle, value, ready=false, generation=0, dirty=0;
let hostCalls={save:0,open:0,png:0,jpg:0,image:0,error:0};
window.failHost=false;
const imageListeners=new Map();
const addListener=document.addEventListener.bind(document), removeListener=document.removeEventListener.bind(document);
document.addEventListener=(type,callback,options)=>{
  if(typeof callback==='function' && callback.toString().includes('this.overlay') && callback.toString().includes('this.options.enableKeyboard')) {
    const types=imageListeners.get(callback)??new Set(); types.add(type); imageListeners.set(callback,types);
  }
  return addListener(type,callback,options);
};
document.removeEventListener=(type,callback,options)=>{
  const types=imageListeners.get(callback); if(types){types.delete(type);if(!types.size)imageListeners.delete(callback);}
  return removeListener(type,callback,options);
};
window.probe = {
  async mount(kind, initial, dark=false, hosted=false, readOnly=false) {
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
      hostCalls={save:0,open:0,png:0,jpg:0,image:0,error:0};
      props={ref,initialSnapshot:initial,dark,onDirty,onReady,readOnly,...(hosted?{fileActions:{
        async save(){if(window.failHost)throw new Error('fixture host save failed');hostCalls.save++;},
        async open(){hostCalls.open++;},async exportImage(format){hostCalls[format]++;},
        async prepareImage(file){hostCalls.image++;if(window.holdImage)return new Promise(resolve=>{window.releaseImage=()=>resolve(file);});return file;},onError(){hostCalls.error++;}
      }}:{})};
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
  styles(){return ['style-probe','button-style-probe'].map(id=>{const style=getComputedStyle(document.getElementById(id));return ['paddingTop','borderTopWidth','borderRadius','backgroundColor','color','boxSizing','fontFamily','fontSize','display','position'].map(key=>[key,style[key]]);});},
  state(){return {ready,dirty,hostCalls,imageListeners:imageListeners.size,imageStyles:[...document.head.querySelectorAll("style")].filter(style=>style.textContent.includes(".image-viewer-control-btn")).length,containers:document.querySelectorAll('.cloud-editor__univer-container').length};},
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
          '<html><head><meta charset="utf-8"></head><body><div id="style-probe" class="Dialog slider-container" style="position:fixed;left:-9999px">outside</div><button id="button-style-probe" style="position:fixed;left:-9999px">outside</button><div id="root" style="position:fixed;inset:0"></div><script type="module" src="/@id/__x00__cloud-probe"></script></body></html>'));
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
  const styleBaseline = await page.evaluate(() => window.probe.styles());
  async function mount(kind, initial, dark = false, hosted = false, readOnly = false) {
    await page.evaluate(([k, v, d, h, r]) => window.probe.mount(k, v, d, h, r), [kind, initial, dark, hosted, readOnly]);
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
  if (process.env.CLOUD_EDITOR_FIXTURE_DIR) { await mkdir(process.env.CLOUD_EDITOR_FIXTURE_DIR,{recursive:true}); await writeFile(join(process.env.CLOUD_EDITOR_FIXTURE_DIR,'workbook.json'),JSON.stringify(saved,null,2)); }
  assert.equal(saved.sheets.sheet1.cellData[0][2].f, "=SUM(A1:B1)");
  assert.equal(saved.sheetOrder.length, 2);
  assert.equal(saved.sheets.sheet1.cellData[0][0].v, 42);
  assert.equal(saved.styles.bold.bl, 1);
  assert.equal(saved.sheets.sheet1.mergeData.length, 1);
  await mount("sheet", saved, true);
  assert.equal((await page.evaluate(() => window.probe.snapshot())).sheets.sheet2.cellData[0][0].v, "中文");
  assert.equal((await page.evaluate(() => window.probe.snapshot())).sheets.sheet1.cellData[0][0].v, 42);
  check("Univer cell edit and restore preserves formula, style, merge and multiple sheets");

  await mount("board", board, false, true);
  await page.getByRole('button', { name: '应用菜单', exact: true }).click();
  await page.locator('[data-testid=save-button]').click();
  await page.waitForFunction(() => window.probe.state().hostCalls.save === 1);
  await page.getByRole('button', { name: '应用菜单', exact: true }).click();
  await page.locator('[data-testid=open-button]').click();
  await page.waitForFunction(() => window.probe.state().hostCalls.open === 1);
  assert.deepEqual((await page.evaluate(() => window.probe.snapshot())).elements, board.elements);
  await page.getByRole('button', { name: '应用菜单', exact: true }).click();
  await page.locator('[data-testid=image-export-button]').hover();
  await page.getByLabel('PNG', { exact: true }).click();
  await page.waitForFunction(() => window.probe.state().hostCalls.png === 1);
  check("Drawnix file menu uses host save/open/export without replacing the current board");
  await page.locator('.cloud-editor--board').dispatchEvent('keydown', { key:'s', ctrlKey:true, bubbles:true });
  await page.waitForFunction(() => window.probe.state().hostCalls.save === 2);
  await page.evaluate(() => { window.failHost=true; });
  await page.locator('.cloud-editor--board').dispatchEvent('keydown', { key:'s', ctrlKey:true, bubbles:true });
  await page.waitForFunction(() => window.probe.state().hostCalls.error === 1);
  await page.evaluate(() => { window.failHost=false; });
  check("Drawnix host shortcuts route errors without unhandled rejections");
  await mount("board", board, true, true, true);
  await page.locator('.cloud-editor--board').dispatchEvent('keydown', { key:'s', ctrlKey:true, bubbles:true });
  assert.equal(await page.evaluate(() => window.probe.state().hostCalls.save), 0);
  assert.deepEqual((await page.evaluate(() => window.probe.snapshot())).elements, board.elements);
  check("read-only board blocks host writes and preserves its snapshot");
  await mount("board", board, false, true);
  await page.evaluate(() => {
    window.holdImage=true;
    const bytes=Uint8Array.from(atob('iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAQAAAC1HAwCAAAAC0lEQVR42mP8/x8AAwMCAO+aV1cAAAAASUVORK5CYII='), char=>char.charCodeAt(0));
    const transfer=new DataTransfer(); transfer.items.add(new File([bytes],'pixel.png',{type:'image/png'}));
    document.querySelector('.board-host-svg').dispatchEvent(new DragEvent('drop',{bubbles:true,cancelable:true,dataTransfer:transfer,clientX:400,clientY:300}));
  });
  await page.waitForFunction(() => window.probe.state().hostCalls.image === 1);
  const beforeDisposeDirty = await page.evaluate(() => window.probe.state().dirty);
  await page.evaluate(async () => { await window.probe.unmount(); window.releaseImage(); window.holdImage=false; });
  await page.waitForTimeout(100);
  assert.equal(await page.evaluate(() => window.probe.state().dirty), beforeDisposeDirty);
  assert.equal(await page.locator('#root > *').count(), 0);
  check("pending image preparation cannot insert into a disposed board");
  for (let index = 0; index < 20; index++) {
    await mount(index % 2 ? "board" : "sheet", index % 2 ? board : workbook, index % 3 === 0);
    assert.equal(await page.locator(".cloud-editor").count(), 1);
    assert.equal(await page.evaluate(() => window.probe.state().imageListeners), 0);
    assert.equal(await page.evaluate(() => window.probe.state().imageStyles), 0);
    if (index % 2 === 0) assert.equal((await page.evaluate(() => window.probe.state())).containers, 1);
  }
  check("20 StrictMode mount/switch cycles own exactly one editor container");
  await page.evaluate(() => window.probe.unmount());
  assert.equal(await page.locator("#root > *").count(), 0);
  assert.deepEqual(await page.evaluate(() => window.probe.styles()), styleBaseline);
  check("lazy editor styles leave unrelated controls unchanged");
  assert.deepEqual(errors, []);
  check("unmount removes all editor DOM without uncaught exceptions");
  console.log(JSON.stringify({ passed, failed: 0, environment: "WSL Chromium; Windows WebView2 pending" }));
} finally {
  await browser?.close();
  await server.close();
  await rm(cacheDir, { recursive: true, force: true });
}
