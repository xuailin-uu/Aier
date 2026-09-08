// Live, read-only marketplace verification. Registration credentials stay in memory.
// Run through pnpm so the verifier uses that exact pnpm executable and store.
import { spawn, execFile } from "node:child_process";
import { readFile, realpath, access } from "node:fs/promises";
import { delimiter, join } from "node:path";
import { promisify } from "node:util";

const source = await readFile(
  new URL(
    "../src-tauri/src/infrastructure/mcp_market_cli.cjs",
    import.meta.url,
  ),
  "utf8",
);
let pnpm = process.env.npm_execpath;
if (!pnpm || !/pnpm\.(?:c?js|mjs)$/i.test(pnpm)) {
  pnpm = undefined;
  for (const directory of (process.env.PATH || "").split(delimiter)) {
    for (const relative of [
      "pnpm",
      "node_modules/pnpm/bin/pnpm.cjs",
      "node_modules/pnpm/bin/pnpm.mjs",
      "node_modules/corepack/dist/pnpm.js",
    ]) {
      try {
        const candidate = await realpath(join(directory, relative));
        if (/pnpm\.(?:c?js|mjs)$/i.test(candidate)) {
          await access(candidate);
          pnpm = candidate;
          break;
        }
      } catch {
        /* try the next installed pnpm entry */
      }
    }
    if (pnpm) break;
  }
}
if (!pnpm)
  throw new Error(
    "未找到 pnpm，请使用 pnpm exec node scripts/verify-mcp-market.mjs",
  );
let credentials;
async function call(args) {
  const child = spawn(process.execPath, ["-e", source], {
    stdio: ["pipe", "pipe", "ignore"],
    detached: process.platform !== "win32",
  });
  let timeout = false;
  let cleanup = Promise.resolve();
  const timer = setTimeout(() => {
    timeout = true;
    if (process.platform === "win32") {
      cleanup = promisify(execFile)(
        "taskkill.exe",
        ["/PID", String(child.pid), "/T", "/F"],
        { timeout: 5000 },
      ).then(() => undefined);
      void cleanup.catch(() => undefined);
    } else {
      try {
        process.kill(-child.pid, "SIGKILL");
      } catch {
        /* already exited */
      }
    }
  }, 90_000);
  let stdout = "";
  child.stdout.setEncoding("utf8");
  child.stdout.on("data", (chunk) => {
    stdout += chunk;
  });
  child.stdin.end(JSON.stringify({ pnpm, args, ...credentials }));
  try {
    await new Promise((resolve, reject) => {
      child.on("close", resolve);
      child.on("error", reject);
    });
    await cleanup;
    if (timeout) throw new Error("timeout");
    const result = JSON.parse(stdout);
    if (!result.ok) throw new Error(result.error);
    return result;
  } finally {
    clearTimeout(timer);
  }
}
const report = {
  checkedAt: new Date().toISOString(),
  cliVersion: "0.0.41",
  checks: [],
};
async function check(name, action) {
  try {
    const summary = await action();
    report.checks.push({ name, status: "passed", ...summary });
  } catch (error) {
    // Only the bridge's stable error codes are reportable; never print raw CLI output.
    const allowed = [
      "auth_required",
      "forbidden",
      "not_found",
      "rate_limited",
      "unavailable",
      "runtime_missing",
      "invalid_response",
      "response_too_large",
      "cli_failed",
      "timeout",
    ];
    report.checks.push({
      name,
      status: "failed",
      error: allowed.includes(error.message)
        ? error.message
        : "invalid_response",
    });
  }
}
try {
  credentials = (
    await call([
      "register",
      "--name",
      "Developer Toolbox MCP Market",
      "--description",
      "MCP marketplace pagination verification",
      "--source",
      "developer-toolbox",
      "--output",
      "json",
    ])
  ).credentials;
  if (!credentials) throw new Error("invalid_response");
  const search = async (args) =>
    (
      await call([
        "mcp",
        "search",
        ...args,
        "--locale",
        "zh-CN",
        "--output",
        "json",
      ])
    ).data;
  let first;
  const summary = (data) => ({
    currentPage: data.currentPage,
    totalPages: data.totalPages,
    totalCount: data.totalCount,
    count: data.items.length,
  });
  await check("all-categories-page-1", async () => {
    first = await search(["--page", "1", "--page-size", "20"]);
    if (
      first.currentPage !== 1 ||
      !first.items.length ||
      !Array.isArray(first.categories)
    )
      throw new Error("invalid_response");
    return { ...summary(first), categories: first.categories };
  });
  await check("consecutive-page-2", async () => {
    const second = await search(["--page", "2", "--page-size", "20"]);
    if (second.currentPage !== 2 || !second.items.length)
      throw new Error("invalid_response");
    const ids = new Set(first?.items.map((item) => item.identifier));
    return {
      ...summary(second),
      overlapWithFirstPage: second.items.filter((item) =>
        ids.has(item.identifier),
      ).length,
    };
  });
  await check("actual-category", async () => {
    const category = first?.items.find((item) =>
      first.categories.includes(item.category),
    )?.category;
    if (!category) throw new Error("invalid_response");
    const data = await search([
      `--category=${category}`,
      "--page",
      "1",
      "--page-size",
      "20",
    ]);
    if (
      !data.items.length ||
      data.items.some((item) => item.category !== category)
    )
      throw new Error("invalid_response");
    return { category, ...summary(data) };
  });
  await check("page-size-one-and-keyword", async () => {
    const data = await search([
      "--q=playwright",
      "--page",
      "1",
      "--page-size",
      "1",
    ]);
    if (data.pageSize !== 1 || data.items.length !== 1)
      throw new Error("invalid_response");
    return summary(data);
  });
  await check("service-detail", async () => {
    const identifier = first?.items[0]?.identifier;
    if (!identifier) throw new Error("invalid_response");
    const args = [
      "mcp",
      "view",
      identifier,
      "--locale",
      "zh-CN",
      "--output",
      "json",
    ];
    let data;
    try {
      data = (await call(args)).data;
    } catch (error) {
      if (error.message !== "auth_required") throw error;
      await call(["auth", "refresh", "--output", "json"]);
      data = (await call(args)).data;
    }
    if (data.identifier !== identifier) throw new Error("invalid_response");
    return { identifier };
  });
} catch {
  report.checks.push({
    name: "registration",
    status: "failed",
    error: "registration_failed",
  });
} finally {
  credentials = undefined;
  console.log(JSON.stringify(report, null, 2));
  if (report.checks.some((check) => check.status === "failed"))
    process.exitCode = 1;
}
