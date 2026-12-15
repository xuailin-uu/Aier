// Run after a WSL frontend build with the project's pinned Playwright runner.
// pnpm --package=playwright@1.62.1 dlx -c "node scripts/verify-mcp-manual-install.mjs dist"
// This checks the actual UI up to the typed IPC boundary. Rust tests cover the real installer.
import assert from "node:assert/strict";
import { existsSync, readFileSync } from "node:fs";
import { delimiter, join, resolve, sep } from "node:path";
import { pathToFileURL } from "node:url";

const entry = process.env.PATH.split(delimiter)
  .flatMap(dir => ["playwright", "playwright-core"].map(pkg => join(dir, "..", pkg, "index.mjs")))
  .find(existsSync);
if (!entry) throw new Error("Use the pinned Playwright runner.");
const { chromium } = await import(pathToFileURL(entry).href);
const dist = resolve(process.argv[2] ?? "dist");
const cases = readFileSync(new URL("../test/fixtures/mcp-registry-remotes.jsonl", import.meta.url), "utf8")
  .trim().split("\n").map(line => JSON.parse(line));
assert.equal(new Set(cases.map(row => row.name)).size, 120);
const browser = await chromium.launch({ executablePath: process.argv[3], headless: true });
try {
  const page = await browser.newPage({ viewport: { width: 1140, height: 860 }, reducedMotion: "reduce" });
  page.setDefaultTimeout(6000);
  const errors = [];
  page.on("pageerror", error => errors.push(error.message));
  await page.route("**/*", route => {
    const url = new URL(route.request().url());
    const file = join(dist, url.pathname === "/" ? "index.html" : decodeURIComponent(url.pathname));
    if (url.origin !== "https://fixture.test" || !file.startsWith(dist + sep) || !existsSync(file)) return route.abort();
    return route.fulfill({ path: file });
  });
  await page.addInitScript(() => {
    window.isTauri = true;
    const callbacks = new Map();
    let id = 0;
    window.probe = { installed: [], opened: [], auth: 0 };
    window.__TAURI_INTERNALS__ = {
      metadata: { currentWindow: { label: "main" }, currentWebview: { label: "main" } },
      transformCallback(fn) { callbacks.set(++id, fn); return id; },
      unregisterCallback(key) { callbacks.delete(key); },
      async invoke(cmd, { request, url, onLink } = {}) {
        const probe = window.probe;
        if (cmd === "list_mcp_plugins") return { items: [], currentPage: 1, pageSize: 50, totalCount: 0, totalPages: 1 };
        if (cmd === "list_ai_general_settings") return {};
        if (cmd.startsWith("list_")) return [];
        if (cmd === "prepare_mcp_plugin_install") {
          const { displayName, config } = request.direct;
          probe.config = config;
          const fields = config.headerNames.map((label, i) => ({
            id: "header." + i, label, required: true, kind: "secret", secret: true, defaultValue: null, choices: [],
          }));
          return { planId: displayName, name: displayName, source: "direct", canonicalName: displayName,
            websiteUrl: "https://provider.test/setup", options: [{ id: "manual-remote", installKind: "remote", fields }] };
        }
        if (cmd === "install_mcp_plugin") {
          const { planId, optionId, values } = request;
          probe.installed.push({ planId, optionId, values, config: probe.config });
          const now = new Date().toISOString();
          const auth = probe.needsLogin;
          probe.detail = {
            id: "fixture", name: planId, canonicalName: planId, marketDetailIdentifier: null, version: "1.0.0",
            createdAt: now, updatedAt: now, installedAt: now, toolCount: 0, transport: probe.config.transport,
            source: "direct", installKind: "remote", fields: [], values: {}, secretConfigured: {}, secretPreviews: {},
            capabilities: { tools: [], prompts: [], resources: [], resourceTemplates: [] },
            testStatus: auth ? "authRequired" : "healthy", oauthSupported: auth, enabled: !auth,
          };
          return probe.detail;
        }
        if (cmd === "get_mcp_plugin") return probe.detail;
        if (cmd === "open_ai_message_link") probe.opened.push(url);
        if (cmd === "authorize_mcp_plugin") {
          probe.auth++;
          onLink.onmessage({ opened: false, url: "https://login.test/authorize?state=fixture" });
          return new Promise((resolve, reject) => {
            probe.cancel = () => reject({ code: "mcp_plugin.cancelled", message: "已取消" });
            probe.grant = () => {
              probe.detail = { ...probe.detail, testStatus: "healthy", oauthConfigured: true };
              resolve(probe.detail);
            };
          });
        }
        if (cmd === "cancel_mcp_plugin_operation") probe.cancel?.();
        if (cmd === "set_mcp_plugin_enabled") return (probe.detail = { ...probe.detail, enabled: true });
        return null;
      },
    };
  });
  const button = name => page.getByRole("button", { name, exact: true }).last();
  const choose = async (id, name) => {
    await page.locator("#mcp-manual-" + id).click();
    await page.getByRole("option", { name, exact: true }).click();
  };
  await page.goto("https://fixture.test/");
  await page.locator('a[href="/settings"]').first().click();
  await page.locator('[data-workspace-path="/settings/ai/plugins"]').first().click();
  for (const [index, row] of cases.entries()) {
    const { name, remotes: [remote] } = row;
    const header = remote.headers[0]?.name;
    const lower = header?.toLowerCase();
    const last = index === cases.length - 1;
    if (last) await page.evaluate(() => { window.probe.needsLogin = true; });
    if (index === 60) await page.emulateMedia({ colorScheme: "dark" });
    await button("添加 MCP 服务").click();
    await choose("kind", remote.type === "sse" ? "SSE（兼容模式）" : "Streamable HTTP");
    await page.locator("#mcp-manual-name").fill(name);
    await page.locator("#mcp-manual-url").fill(remote.url);
    if (lower === "authorization") await choose("auth", "Bearer Token");
    else if (lower === "x-api-key") await choose("auth", "API Key（X-API-Key）");
    else if (header) {
      await choose("auth", "自定义请求头");
      await page.locator("#mcp-manual-headers").fill(header);
    }
    await button("下一步").click();
    if (header) await page.locator("#mcp-install-header-0").fill("fixture");
    if (last) await button("打开服务商说明 · provider.test").click();
    await button("安装并测试").click();
    await page.locator(".mcp-install-panel").waitFor({ state: "hidden" });
    const result = await page.evaluate(() => window.probe.installed.at(-1));
    assert.equal(result.planId, name);
    assert.equal(result.optionId, "manual-remote");
    assert.deepEqual(result.values, header ? { "header.0": "fixture" } : {});
    assert.equal(result.config.url, remote.url);
    assert.equal(result.config.transport, remote.type === "sse" ? "legacySse" : "streamableHttp");
    assert.deepEqual(result.config.headerNames.map(key => key.toLowerCase()), lower ? [lower] : []);
    console.log("UI", name, "OK");
  }
  assert.equal(await page.evaluate(() => window.probe.auth), 0);
  await button("登录并授权").click();
  await button("重新打开浏览器").click();
  assert.ok(await button("测试连接").isDisabled());
  await button("取消授权").click();
  await button("登录并授权").click();
  await page.evaluate(() => window.probe.grant());
  await button("启用服务").click();
  await button("启用服务").waitFor({ state: "hidden" });
  assert.deepEqual(await page.evaluate(() => window.probe.opened), ["https://provider.test/setup", "https://login.test/authorize?state=fixture"]);
  assert.equal(await page.evaluate(() => window.probe.installed.length), cases.length);
  assert.equal(await page.evaluate(() => window.probe.detail.enabled), true);
  assert.deepEqual(errors, []);
  console.log("PASS manual UI, external links, cancel, retry and enable");
} finally {
  await browser.close();
}
