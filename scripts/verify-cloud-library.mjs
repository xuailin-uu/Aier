// pnpm --package=playwright@1.62.1 dlx -c 'node scripts/verify-cloud-library.mjs [chromium executable]'
import assert from "node:assert/strict";
import { existsSync } from "node:fs";
import { mkdtemp, rm } from "node:fs/promises";
import { tmpdir } from "node:os";
import { delimiter, dirname, join, resolve } from "node:path";
import { fileURLToPath, pathToFileURL } from "node:url";
import { createServer } from "vite";
const root = resolve(dirname(fileURLToPath(import.meta.url)), "..");
const entry = (process.env.PATH ?? "").split(delimiter).map((directory) => join(directory, "..", "playwright", "index.mjs")).find(existsSync);
if (!entry) throw new Error("Use the pinned pnpm dlx runner");
const { chromium } = await import(pathToFileURL(entry).href);
const cacheDir = await mkdtemp(join(tmpdir(), "cloud-library-probe-"));
const harness = `
import React from 'react'; import {createRoot} from 'react-dom/client';
import {QueryClient,QueryClientProvider} from '@tanstack/react-query';
import {MemoryRouter} from 'react-router-dom';
import {mockIPC} from '@tauri-apps/api/mocks';
import {WorkspaceProtectionProvider,useWorkspaceProtection} from '/src/components/shell/WorkspaceProtection.tsx';
import {CloudDocumentsEntry} from '/src/features/cloud-documents/index.ts';
import {createLibraryMock} from '/src/features/cloud-documents/library-mock.ts';
import {Toaster} from 'sonner';
import '/src/styles/tokens.css'; import '/src/styles/app.css';
window.libraryMock=createLibraryMock();
if(new URLSearchParams(location.search).has('migrationError'))window.libraryMock.failMigration();
mockIPC((command,args)=>window.libraryMock.invoke(command,args));
function ExitProbe(){const guard=useWorkspaceProtection();return React.createElement('button',{id:'exit-probe',onClick:()=>guard.request(['/files/drafts'],()=>{window.didExit=true;})},'exit')}
createRoot(document.getElementById('root')).render(React.createElement(QueryClientProvider,{client:new QueryClient()},React.createElement(WorkspaceProtectionProvider,null,React.createElement(ExitProbe),React.createElement(MemoryRouter,null,React.createElement(CloudDocumentsEntry)),React.createElement(Toaster))));
`;
const server = await createServer({ root, cacheDir, server: { port: 1423, host: "127.0.0.1", strictPort: true }, plugins: [{
  name: "cloud-library-probe",
  resolveId(id) { if (id === "virtual:library-probe") return "\0library-probe.tsx"; },
  load(id) { if (id === "\0library-probe.tsx") return harness; },
  configureServer(vite) { vite.middlewares.use("/library-probe", async (_request, response) => {
    response.setHeader("Content-Type", "text/html");
    response.end(await vite.transformIndexHtml("/library-probe", '<html><head><meta charset="utf-8"></head><body><div id="root" style="position:fixed;inset:0 0 32px"></div><footer id="bottom-status-bar-left-slot" style="position:fixed;bottom:0"></footer><div id="bottom-status-bar-right-slot"></div><script type="module" src="/@id/__x00__library-probe.tsx"></script></body></html>'));
  }); },
}] });
let browser; const errors=[];
try {
  await server.listen();
  browser = await chromium.launch({ headless: true, ...(process.argv[2] ? { executablePath: process.argv[2] } : {}) });
  const page = await browser.newPage({ viewport: { width: 1280, height: 800 } });
  page.on("pageerror", (error) => { errors.push(error.message); console.error("PAGE ERROR",error.message); });
  await page.goto("http://127.0.0.1:1423/library-probe");
  await page.getByText("此目录为空", { exact: true }).waitFor();
  assert.equal(await page.locator(".cm-editor").count(), 0);
  await page.getByRole("button", { name: "新建", exact: true }).first().click();
  await page.getByRole("menuitem", { name: "普通文本（任意扩展名）" }).click();
  await page.getByRole("textbox", { name: "名称", exact: true }).fill("任意.custom");
  await page.getByRole("alertdialog").getByRole("button", { name: "保存", exact: true }).click();
  await page.locator(".cm-content").fill("文本第一版");
  await page.waitForFunction(() => [...window.libraryMock.documents.values()][0]?.content === "文本第一版");
  console.log("PASS arbitrary extension create/edit/autosave");
  await page.getByRole("button", { name: "任意.custom", exact: true }).click();
  assert.match(await page.locator(".cm-content").innerText(), /文本第一版/);
  await page.evaluate(() => window.libraryMock.failNextSave());
  await page.locator(".cm-content").fill("未保存的修改");
  await page.getByText("保存失败，修改仍保留", { exact: true }).waitFor();
  assert.match(await page.locator(".cm-content").innerText(), /未保存的修改/);
  await page.evaluate(() => window.libraryMock.failNextSave());
  await page.locator("#exit-probe").click();
  await page.waitForTimeout(100);
  assert.equal(await page.evaluate(() => window.didExit === true), false);
  assert.match(await page.locator(".cm-content").innerText(), /未保存的修改/);
  await page.getByRole("button", { name: "保存", exact: true }).click();
  await page.waitForFunction(() => [...window.libraryMock.documents.values()][0]?.content === "未保存的修改");
  console.log("PASS save failure retains buffer and explicit retry succeeds");
  await page.getByRole("button", { name: "任意.custom", exact: true }).click({ button: "right" });
  await page.getByRole("menuitem", { name: "移入回收站" }).click();
  await page.getByRole("alertdialog").getByRole("button", { name: "删除", exact: true }).click();
  await page.getByRole("button", { name: "回收站", exact: true }).click();
  await page.getByRole("button", { name: "任意.custom", exact: true }).click({ button: "right" });
  await page.getByRole("menuitem", { name: "恢复", exact: true }).click();
  await page.getByText("回收站为空", { exact: true }).waitFor();
  await page.getByRole("button", { name: "返回文档库", exact: true }).click();
  await page.getByRole("button", { name: "任意.custom", exact: true }).click();
  assert.match(await page.locator(".cm-content").innerText(), /未保存的修改/);
  console.log("PASS trash/restore/reopen retains content");
  await page.locator(".cm-content").fill("退出前最后修改");
  await page.locator("#exit-probe").click();
  await page.waitForFunction(() => window.didExit === true);
  assert.equal(await page.evaluate(() => [...window.libraryMock.documents.values()][0].content), "退出前最后修改");
  await page.getByRole("button", { name: "新建", exact: true }).first().click();
  await page.getByRole("menuitem", { name: "Markdown", exact: true }).click();
  await page.getByRole("textbox", { name: "名称", exact: true }).fill("验证.md");
  await page.getByRole("alertdialog").getByRole("button", { name: "保存", exact: true }).click();
  const markdown = page.locator('[data-slate-editor]');
  await markdown.waitFor();
  await markdown.click();
  await page.keyboard.insertText("Markdown 待转换内容");
  await page.evaluate(() => { window.didExit = false; document.querySelector('#exit-probe').click(); });
  await page.waitForFunction(() => window.didExit === true);
  assert.match(await page.evaluate(() => [...window.libraryMock.documents.values()].find(value => value.meta.name === '验证.md').content), /Markdown 待转换内容/);
  await page.getByRole("button", { name: "任意.custom", exact: true }).click();
  assert.match(await page.locator(".cm-content").innerText(), /退出前最后修改/);
  await page.getByRole("button", { name: "验证.md", exact: true }).click();
  assert.match(await markdown.innerText(), /Markdown 待转换内容/);
  console.log("PASS Markdown immediate close flush and A/B switch preserve both buffers");
  await page.goto("http://127.0.0.1:1423/library-probe?migrationError=1");
  await page.getByText("模拟旧草稿迁移失败", { exact: true }).waitFor();
  await page.getByRole("button", { name: "打开旧草稿", exact: true }).click();
  await page.getByRole("region", { name: "快速草稿", exact: true }).waitFor();
  await page.getByRole("button", { name: "返回云文档", exact: true }).click();
  await page.getByText("模拟旧草稿迁移失败", { exact: true }).waitFor();
  console.log("PASS failed legacy migration keeps recovery entry accessible");
  assert.deepEqual(errors, []);
  console.log("PASS workspace close waits for flush; no page errors");
  console.log(JSON.stringify({ passed: 6, failed: 0, environment: "isolated typed IPC fixture; Rust filesystem tests separate" }));
} finally { await browser?.close(); await server.close(); await rm(cacheDir, { recursive: true, force: true }); }
