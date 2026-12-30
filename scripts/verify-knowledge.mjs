import assert from "node:assert/strict";
import { existsSync } from "node:fs";
import { mkdir, readFile } from "node:fs/promises";
import { createRequire } from "node:module";
import { delimiter, join, resolve, sep } from "node:path";
import { replies } from "./team-acceptance/fixture.mjs";

const require = createRequire(import.meta.url);
const playwright = process.env.P ?? process.env.PATH.split(delimiter).map(dir => resolve(dir, "..", "playwright"))
  .find(dir => existsSync(join(dir, "index.mjs"))) ?? "playwright";
const { chromium } = require(playwright);
const mocks = await readFile(require.resolve("@tauri-apps/api/mocks"), "utf8");
const dist = resolve(process.argv[2] ?? "dist");
const out = resolve(process.argv[3] ?? "output/knowledge");
await mkdir(out, { recursive: true });

function install({ mockIPC, mockWindows }, replies, theme, cover) {
  window.isTauri = true;
  mockWindows("main");
  localStorage.setItem("developer-toolbox.ui", JSON.stringify({ theme, version: 1 }));
  localStorage.setItem("toolbox:workspace-resume-v1", JSON.stringify({ path: "/ai/knowledge", tabPaths: ["/ai/knowledge"], split: null }));
  const names = ["产品设计规范", "研发手册", "客户支持", "数据分析", "接口文档", "会议纪要", "技术分享", "项目归档"];
  const bases = Array.from({ length: 77 }, (_, i) => ({
    id: String(i), name: names[i % names.length] + (i < 8 ? "" : " " + (i + 1)),
    description: ["产品与交互设计参考", "工程实践和常见问题", "帮助中心与操作指南", "团队共享资料"][i % 4],
    favorite: i % 7 === 0, coverKind: i === 76 ? "local" : "none", coverUrl: null, createdAt: "2026-12-22", updatedAt: "2026-12-22",
  }));
  const traces = Array.from({ length: 47 }, (_, i) => ({
    id: "trace-" + i, knowledgeBaseId: bases[i].id, knowledgeBaseName: bases[i].name,
    documentId: "doc-" + i, documentName: ["使用指南.pdf", "架构说明.md", "数据字典.xlsx", "接入文档.docx"][i % 4],
    attempt: i % 3 + 1, status: ["completed", "failed", "cancelled", "completed"][i % 4],
    startedAt: new Date(Date.UTC(2026, 11, 29, 5, 40 - i)).toISOString(), durationMs: 1500 + i * 25,
  }));
  const settings = {
    schemaVersion: 1, models: { llmModelId: null, embeddingModelId: "model1", embeddingDimensions: 1024, embeddingBatchSize: 32, embeddingConcurrency: 1, rerankModelId: null },
    storage: { engine: null, dimensions: null, connectionUpdatedAt: null },
    parsing: { rules: ["docx","doc","pptx","xlsx","xls","csv","image","code","html","htm","json","jsonl","xml","md","txt","complexPdf","scannedPdf","pdf"]
      .map(fileType => ({ fileType, engine: ["image","complexPdf","scannedPdf","pdf"].includes(fileType) ? "mineru" : "markitdown" })) },
    chunking: { strategy: "auto", chunkSize: 512, overlap: 80, separators: ["\n\n","\n","。","！","?","；",";"], parentChild: false, parentSize: 4096, childSize: 384, generateQuestions: false, questionCount: 3, questionRequirements: "" },
  };
  const model = replies.list_ai_models[0];
  for (const [index, size] of [1024, 768].entries()) replies.list_ai_models.push({
    ...model, purpose: "embedding", category: "embedding", id: "model" + (index + 1), displayName: "Embedding " + size,
    modelId: "emb-" + size, config: { ...model.config, embeddingDimensions: [size] },
  });
  Object.assign(replies, {
    list_knowledge_bases: bases, get_knowledge_base_settings: settings, list_knowledge_documents: [],
    get_knowledge_document_queue_progress: { total: 0, waiting: 0, processing: 0, completed: 0, failed: 0, cancelled: 0 },
    get_vector_database_settings: { defaultEngine: "qdrant", configs: [{ engine: "qdrant", testStatus: "healthy", name: "本地向量库" }] },
    get_parser_engine_settings: { markItDown: { test: { status: "healthy" } }, minerU: { test: { status: "healthy" }, config: { mode: "api" } } },
    record_frontend_performance: null,
  });
  window.audit = { covers: [], uploads: [], saves: [], pages: [], unknown: [], mode: "normal" };
  mockIPC(async (cmd, args) => {
    const log = window.audit;
    if (cmd === "read_knowledge_cover") {
      log.covers.push(args.request.knowledgeBaseId);
      return cover;
    }
    if (cmd === "list_knowledge_document_traces") {
      const { page, pageSize } = args.request;
      log.pages.push(page);
      if (log.mode === "error") throw { code: "fixture", message: "读取记录失败", requestId: "fixture" };
      if (log.mode === "empty") return { total: 0, items: [] };
      if (log.mode === "loading") await new Promise(resolve => { log.release = resolve; });
      return { total: traces.length, items: traces.slice((page - 1) * pageSize, page * pageSize) };
    }
    if (cmd === "get_knowledge_document_traces") {
      const item = traces.find(t => t.documentId === args.request.documentId);
      const spans = ["queue","prepare","parsing","chunking","storage","embedding","write","finalize"].map((stage, i) =>
        ({ stage, startMs: 180*i, endMs: 180*(i+1), durationMs: 180, status: "completed", runs: 1, details: [] }));
      return [{ ...item, id: "newer", attempt: 4, spans }, { ...item, spans }];
    }
    if (cmd === "upload_knowledge_document") {
      log.uploads.push([args.request.relativePath, args.request.engine]);
      return {};
    }
    if (cmd === "save_knowledge_base_settings") {
      const { section, value } = args.request.patch;
      log.saves.push({ section, value });
      settings[section] = value;
      return structuredClone(settings);
    }
    if (cmd === "list_knowledge_bases") log.start = performance.now();
    if (Object.hasOwn(replies, cmd)) return structuredClone(replies[cmd]);
    log.unknown.push(cmd);
    throw { code: "fixture", message: "未模拟命令 " + cmd, requestId: "fixture" };
  }, { shouldMockEvents: true });
}

const cover = "data:image/png;base64," + (await readFile("src-tauri/icons/32x32.png")).toString("base64");
const browser = await chromium.launch();
const errors = [];
async function open(theme, root = dist) {
  const page = await browser.newPage({ viewport: { width: 1440, height: 900 }, locale: "zh-CN", timezoneId: "Asia/Shanghai", colorScheme: "light", serviceWorkers: "block" });
  page.setDefaultTimeout(6000);
  page.on("pageerror", error => errors.push(error.message));
  await page.route("**/*", async route => {
    const url = new URL(route.request().url());
    const path = resolve(root, "." + (url.pathname === "/" ? "/index.html" : url.pathname));
    if (url.origin === "https://knowledge.test" && path.startsWith(root + sep) && existsSync(path)) return route.fulfill({ path });
    errors.push("Blocked " + url.pathname);
    return route.abort();
  });
  await page.addInitScript({ content: "(() => {const exports = {};\n" + mocks + "\n(" + install + ")(exports," + JSON.stringify(replies) + "," + JSON.stringify(theme) + "," + JSON.stringify(cover) + ");})();" });
  await page.goto("https://knowledge.test/", { waitUntil: "domcontentloaded" });
  return page;
}

async function check(page, theme) {
  const button = name => page.getByRole("button", { name, exact: true });
  const shot = async name => {
    await page.evaluate(() => document.fonts.ready);
    await page.waitForTimeout(300);
    await page.screenshot({ path: join(out, theme + "-" + name + ".png"), animations: "disabled" });
  };
  await button("打开知识库：产品设计规范").waitFor();
  await button("打开知识库：客户支持").waitFor();
  const count = await page.locator(".knowledge-card").count();
  assert.ok(count > 1 && count < 77);
  assert.equal(await page.getByLabel("知识库分页").count(), 0);
  const style = locator => locator.evaluate(node => {
    const { backgroundColor, color, opacity, outlineStyle } = getComputedStyle(node);
    return { backgroundColor, color, opacity, outlineStyle };
  });
  const trigger = button("全部知识库 Trace");
  const normal = await style(trigger);
  await trigger.hover();
  await page.waitForTimeout(250);
  const hover = await style(trigger);
  await page.mouse.down();
  await page.waitForTimeout(250);
  const active = await style(trigger);
  await page.mouse.move(10, 10);
  await page.mouse.up();
  const selected = await style(page.locator(".knowledge-filters [data-state=on]"));
  assert.notEqual(hover.backgroundColor, normal.backgroundColor);
  console.log(theme, { normal, hover, active, selected });
  await shot("home");
  assert.deepEqual(await page.evaluate(() => window.audit.covers), []);
  const scroll = page.locator(".knowledge-card-scroll");
  await scroll.evaluate(el => el.scrollTop = el.scrollHeight);
  await button("打开知识库：数据分析 76").waitFor();
  assert.equal(await button("打开知识库：产品设计规范").count(), 0);
  await page.waitForFunction(() => window.audit.covers.length > 0);
  assert.deepEqual(await page.evaluate(() => window.audit.covers), ["76"]);
  await button("打开知识库：数据分析 76").click();
  await button("返回知识库").click();
  await button("打开知识库：数据分析 76").waitFor();
  const search = page.getByLabel("搜索知识库", { exact: true });
  await search.fill("找不到此库");
  await page.getByText("没有符合条件的知识库").waitFor();
  if (theme === "light") await shot("no-results");
  await search.fill("产品设计规范");
  await button("打开知识库：产品设计规范").waitFor();
  await search.fill("");
  await button("打开知识库：客户支持").waitFor();
  if (theme === "system") {
    await page.emulateMedia({ colorScheme: "dark" });
    await page.locator('html[data-theme="dark"]').waitFor();
    await shot("dark");
    await button("全部知识库 Trace").click();
    await page.locator(".knowledge-trace-history tbody tr").first().waitFor();
    await shot("trace-dark");
    await page.emulateMedia({ colorScheme: "light" });
    await page.locator('html[data-theme="light"]').waitFor();
    await shot("trace-light");
    return;
  }
  if (theme === "light") {
    await button("打开知识库：产品设计规范").click();
    const files = ["文档.doc", "数据.xlsx", "笔记.jsonl", "main.rs", "封面.webp", "说明.pdf"];
    await page.locator('input[type="file"][accept][multiple]').first().setInputFiles(files.map(name =>
      ({ name, mimeType: "application/octet-stream", buffer: Buffer.from("isolated fixture") })));
    await button("确认上传并处理").waitFor();
    await shot("upload");
    await button("确认上传并处理").click();
    await page.waitForFunction(() => window.audit.uploads.length === 6);
    assert.deepEqual(await page.evaluate(() => window.audit.uploads), files.map((name, i) => [name, i < 4 ? "markitdown" : "mineru"]));
    await button("返回知识库").click();
    await page.locator("[data-sonner-toast]").waitFor({ state: "hidden" });
  }
  await button("更多操作：产品设计规范").click();
  await page.getByRole("menuitem", { name: "编辑" }).click();
  const back = button("返回知识库");
  await back.waitFor();
  const title = await page.locator(".knowledge-navigation-title").boundingBox();
  const rect = await back.boundingBox();
  assert.ok(Math.abs(rect.y + rect.height / 2 - title.y - title.height / 2) < 1);
  assert.ok(await button("保存").isDisabled());
  console.log(theme, "disabled", await style(button("保存")), "required", await style(page.locator(".knowledge-required").first()));
  await shot("general");
  await button("模型配置").click();
  await page.locator('input[readonly]').first().waitFor();
  assert.equal(await page.locator('input[readonly]').first().inputValue(), "1024 维");
  assert.equal(await page.getByText(/重排序模型/).count(), 0);
  await button("Embedding 模型").click();
  await page.getByText("Embedding 768", { exact: false }).first().click();
  assert.equal(await page.locator('input[readonly]').first().inputValue(), "768 维");
  const concurrency = page.getByLabel("Embedding 并发数", { exact: true });
  for (const value of ["", "0", "1.5", "17"]) {
    await concurrency.fill(value);
    assert.ok(await concurrency.evaluate(el => !el.validity.valid));
  }
  await concurrency.fill("16");
  await shot("models");
  await button("保存").click();
  await page.waitForFunction(() => window.audit.saves[0]?.value.embeddingConcurrency === 16);
  assert.equal(await page.evaluate(() => window.audit.saves[0].value.embeddingDimensions), 768);
  await button("向量存储").click();
  await page.locator("[data-sonner-toast]").waitFor({ state: "hidden" });
  await page.locator('input[value*="本地向量库"]').waitFor();
  if (theme === "light") await shot("storage");
  await button("解析引擎").click();
  await page.getByText("Office 文档").waitFor();
  await shot("parsing");
  const pdf = page.getByRole("combobox", { name: "其他 PDF", exact: true });
  assert.equal(await pdf.innerText(), "MinerU");
  const waitForChoice = label => page.waitForFunction(text =>
    document.activeElement?.getAttribute("role") === "option" && document.activeElement.textContent.includes(text), label);
  for (const [current, key, next] of [["MinerU", "ArrowDown", "MarkItDown"], ["MarkItDown", "ArrowUp", "MinerU"]]) {
    await pdf.click();
    await waitForChoice(current);
    assert.equal(await page.getByRole("option", { name: current }).getAttribute("aria-selected"), "true");
    if (theme === "light" && current === "MinerU") await shot("parser-select");
    await page.keyboard.press(key);
    await waitForChoice(next);
    await page.keyboard.press("Enter");
    await page.getByRole("listbox").waitFor({ state: "detached" });
    assert.equal(await pdf.innerText(), next);
  }
  await button("分块设置").click();
  const handles = page.locator(".knowledge-separator .drag-handle");
  await handles.first().waitFor();
  const first = await handles.first().boundingBox();
  const second = await handles.nth(1).boundingBox();
  await page.mouse.move(first.x + 10, first.y + 10);
  await page.mouse.down();
  await page.mouse.move(second.x + 10, second.y + 10, { steps: 8 });
  await page.waitForTimeout(250);
  if (theme === "light") await shot("drag");
  await page.mouse.up();
  await page.waitForFunction(() => document.querySelector(".knowledge-separator").textContent.includes("单换行"));
  await handles.first().focus();
  await page.keyboard.press("Space");
  await page.keyboard.press("ArrowDown");
  await page.waitForTimeout(300);
  await page.keyboard.press("Space");
  await page.waitForFunction(() => document.querySelector(".knowledge-separator").textContent.includes("双换行"));
  await handles.first().focus();
  await page.keyboard.press("Space");
  await page.keyboard.press("ArrowDown");
  await page.waitForTimeout(300);
  await page.keyboard.press("Space");
  await page.locator(".knowledge-detail-content").evaluate(el => el.scrollTop = 0);
  console.log(theme, "drag keyboard focus", await style(handles.nth(1)));
  await shot("chunking");
  await button("保存").click();
  await page.waitForFunction(() => window.audit.saves[1]?.section === "chunking");
  assert.deepEqual(await page.evaluate(() => window.audit.saves[1].value.separators.slice(0, 2)), ["\n", "\n\n"]);
  await back.click();
  await button("打开知识库：客户支持").waitFor();
  await page.locator("[data-sonner-toast]").waitFor({ state: "hidden" });
  assert.deepEqual(await page.evaluate(() => window.audit.pages), []);
  await button("全部知识库 Trace").click();
  const history = page.locator(".knowledge-trace-history");
  await history.getByText("使用指南.pdf").first().waitFor();
  await shot("trace");
  assert.equal(await history.locator("tbody tr").count(), 20);
  assert.equal(await history.locator(".knowledge-trace-scroll").evaluate(el => el.scrollWidth > el.clientWidth), false);
  const footer = history.locator("nav");
  const y = (await footer.boundingBox()).y;
  await history.locator(".knowledge-trace-scroll").evaluate(el => el.scrollTop = el.scrollHeight);
  assert.ok(await history.locator(".knowledge-trace-scroll").evaluate(el => el.scrollTop > 0));
  assert.equal((await footer.boundingBox()).y, y);
  await footer.locator(".ant-pagination-next button").click();
  await history.getByText("技术分享 23").waitFor();
  const area = history.locator(".knowledge-trace-scroll");
  await area.evaluate(el => el.scrollTop = el.scrollHeight);
  const detailTop = await area.evaluate(el => el.scrollTop);
  await history.getByRole("button", { name: "使用指南.pdf" }).last().click();
  await page.getByText(/Trace ID: trace-36$/).waitFor();
  if (theme === "light") await shot("detail");
  await button("关闭 Trace").click();
  await history.waitFor();
  assert.equal(await area.evaluate(el => el.scrollTop), detailTop);
  await footer.locator(".ant-pagination-next button").click();
  await history.getByText("技术分享 47").waitFor();
  assert.equal(await history.locator("tbody tr").count(), 7);
  assert.ok(await footer.locator(".ant-pagination-next button").isDisabled());
  await button("关闭记录").click();
  assert.deepEqual(await page.evaluate(() => window.audit.pages), [1, 2, 3]);
  if (theme === "light") {
    for (const mode of ["empty", "error", "loading"]) {
      await page.evaluate(mode => { window.audit.mode = mode; }, mode);
      await button("全部知识库 Trace").click();
      await history.getByText({ error: "读取记录失败", empty: "暂无文档处理记录", loading: "正在读取 Trace…" }[mode]).waitFor();
      await shot(mode);
      if (mode === "loading") await page.evaluate(() => window.audit.release());
      await button("关闭记录").click();
    }
  }
  assert.deepEqual(await page.evaluate(() => window.audit.unknown), []);
  console.log(theme, { count }, await page.evaluate(() => ({ pages: window.audit.pages, unknown: window.audit.unknown })));
}

try {
  if (process.env.COMPARE_DIST) {
    for (let round = 1; round <= 5; round++) {
      for (const [version, dir] of [["before", resolve(process.env.COMPARE_DIST)], ["after", dist]]) {
        const page = await open("light", dir);
        try {
          const sample = await page.evaluate(async () => {
            const ready = () => {
              const first = document.querySelector(".knowledge-card-open");
              return document.querySelectorAll(".knowledge-card-open").length >= 5 && first?.checkVisibility({ checkOpacity: true })
                && first.getBoundingClientRect().height > 0 && !first.disabled && getComputedStyle(first.closest(".knowledge-card")).opacity === "1";
            };
            while (!ready()) {
              if (performance.now() > 15000) throw Error("cards not ready");
              await new Promise(requestAnimationFrame);
            }
            await document.fonts.ready;
            await new Promise(requestAnimationFrame);
            return { navigationMs: performance.now(), queryToCardsMs: performance.now() - window.audit.start,
              cards: document.querySelectorAll(".knowledge-card-open").length, errors: window.audit.unknown };
          });
          console.log(JSON.stringify({ version, round, ...sample }));
          if (version === "before") assert.equal(sample.cards, 24);
          else assert.equal(await page.getByLabel("知识库分页").count(), 0);
        } finally { await page.close(); }
      }
    }
  } else for (const theme of ["light", "dark", "system"]) {
    const page = await open(theme);
    try { await check(page, theme); }
    catch (error) {
      console.error(errors, await page.evaluate(() => document.body.innerText.slice(0, 800)));
      await page.screenshot({ path: join(out, theme + "-failure.png") });
      throw error;
    } finally { await page.close(); }
  }
  assert.deepEqual(errors, []);
} finally { await browser.close(); }
