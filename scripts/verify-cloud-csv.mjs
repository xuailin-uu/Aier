// Isolated CSV/Univer regression probe, using the existing pinned Playwright runner.
import assert from "node:assert/strict";
import { existsSync } from "node:fs";
import { rm } from "node:fs/promises";
import { createBuildTempDir } from "./build-storage.mjs";
import { delimiter, dirname, join, resolve } from "node:path";
import { fileURLToPath, pathToFileURL } from "node:url";
import { createServer } from "vite";

const root = resolve(dirname(fileURLToPath(import.meta.url)), "..");
const entry = (process.env.PATH ?? "").split(delimiter).map(directory => join(directory, "..", "playwright", "index.mjs")).find(existsSync);
if (!entry) throw new Error("Use the pinned pnpm Playwright runner");
const { chromium } = await import(pathToFileURL(entry).href);
const cacheDir = await createBuildTempDir("cloud-csv-probe-");
const harness = `
import React from 'react'; import {createRoot} from 'react-dom/client';
import {QueryClient,QueryClientProvider} from '@tanstack/react-query';
import {MemoryRouter} from 'react-router-dom'; import {mockIPC} from '@tauri-apps/api/mocks';
import {WorkspaceProtectionProvider} from '/src/components/shell/WorkspaceProtection.tsx';
import {CloudDocumentsEntry} from '/src/features/cloud-documents/index.ts';
import {createLibraryMock} from '/src/features/cloud-documents/library-mock.ts';
import {Toaster} from 'sonner';
import '/src/styles/tokens.css'; import '/src/styles/app.css';
window.libraryMock=createLibraryMock();
mockIPC((command,args)=>window.libraryMock.invoke(command,args));
createRoot(document.getElementById('root')).render(React.createElement(QueryClientProvider,{client:new QueryClient()},React.createElement(WorkspaceProtectionProvider,null,React.createElement(MemoryRouter,null,React.createElement(CloudDocumentsEntry)),React.createElement(Toaster))));
`;
const server = await createServer({ root, cacheDir, optimizeDeps: { include: ["xlsx"] }, server: { port: 0, host: "127.0.0.1", watch: { ignored: ["**/src-tauri/**", "**/.env", "**/.env.*"] } }, plugins: [{
  name: "cloud-csv-probe",
  resolveId(id) { if (id === "virtual:csv-probe") return "\0csv-probe.tsx"; },
  load(id) { if (id === "\0csv-probe.tsx") return harness; },
  configureServer(vite) { vite.middlewares.use("/csv-probe", async (_request, response) => {
    response.setHeader("Content-Type", "text/html");
    response.end(await vite.transformIndexHtml("/csv-probe", '<html><head><meta charset="utf-8"></head><body><div id="root" style="position:fixed;inset:0 0 32px"></div><footer id="bottom-status-bar-left-slot" style="position:fixed;bottom:0"></footer><div id="bottom-status-bar-right-slot"></div><script type="module" src="/@id/__x00__csv-probe.tsx"></script></body></html>'));
  }); },
}] });
let browser;
const errors = [];
try {
  await server.listen();
  const address = server.httpServer.address();
  assert.ok(address && typeof address === "object");
  browser = await chromium.launch({ headless: true });
  const page = await browser.newPage({ viewport: { width: 1280, height: 850 } });
  page.setDefaultTimeout(45_000);
  page.on("pageerror", error => { errors.push(error.message); console.error("PAGE ERROR", error.message); });
  await page.goto(`http://127.0.0.1:${address.port}/csv-probe`);
  await page.getByText("此目录为空", { exact: true }).waitFor();
  const original = '编号,名称\r\n00123,中文商品\r\n';
  for (const [index, kind] of ["text", "binary"].entries()) {
    const name = `CSV-${kind}.csv`;
    await page.evaluate(({ name, kind, original }) => window.libraryMock.selectImport({ name, kind, content: kind === "binary" ? btoa(unescape(encodeURIComponent(original))) : original, encoding: "utf8" }), { name, kind, original });
    await page.getByRole("button", { name: "新建", exact: true }).first().click();
    await page.getByRole("menuitem", { name: "本地上传", exact: true }).hover();
    await page.getByRole("menuitem", { name: "上传文件", exact: true }).click();
    await page.getByRole("button", { name: `打开 ${name}`, exact: true }).click();
    await page.locator(".cloud-documents__title-button").filter({ hasText: name }).waitFor();
    await page.waitForFunction(() => [...document.querySelectorAll(".cloud-editor--sheet canvas")].some(canvas => canvas.clientHeight > 100));
    assert.equal(await page.locator(".cm-editor").count(), 0);
    await page.waitForTimeout(800);
    assert.equal(await page.evaluate(({ name, kind }) => { const value = [...window.libraryMock.documents.values()].find(document => document.meta.name === name).content; return kind === "binary" ? decodeURIComponent(escape(atob(value))) : value; }, { name, kind }), original);
    console.log(`PASS ${kind} CSV uploads into Univer without rewriting unchanged content`);
    await page.getByRole("button", { name: "关闭上传面板", exact: true }).click();
    const box = await page.locator(".cloud-editor--sheet").boundingBox();
    assert.ok(box);
    await page.mouse.click(box.x + 90, box.y + 136);
    await page.keyboard.press("Control+Home");
    await page.keyboard.press("ArrowRight");
    await page.keyboard.press("ArrowDown");
    await page.keyboard.type(`edited-${kind}-csv`);
    await page.keyboard.press("Enter");
    await page.getByRole("button", { name: "保存", exact: true }).click();
    await page.waitForFunction(({ name, kind }) => { const value = [...window.libraryMock.documents.values()].find(document => document.meta.name === name).content; return (kind === "binary" ? atob(value) : value).includes(`edited-${kind}-csv`); }, { name, kind });
    assert.equal(await page.evaluate(() => window.libraryMock.documents.size), index + 1);
    console.log(`PASS ${kind} CSV edits save to the original record without a workbook copy`);
    await page.evaluate(() => { document.documentElement.dataset.theme = "dark"; });
    await page.getByRole("button", { name: "主页", exact: true }).first().click();
    await page.getByRole("treeitem", { name, exact: true }).click();
    await page.waitForFunction(() => [...document.querySelectorAll(".cloud-editor--sheet canvas")].some(canvas => canvas.clientHeight > 100));
    console.log(`PASS ${kind} CSV reopens in Univer after save`);
  }
  assert.deepEqual(errors, []);
  console.log("PASS no browser page errors");
} finally {
  await browser?.close();
  await server.close();
  await rm(cacheDir, { recursive: true, force: true });
}
