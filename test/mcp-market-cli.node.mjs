import assert from "node:assert/strict";
import { spawn } from "node:child_process";
import { readFile } from "node:fs/promises";
import { fileURLToPath } from "node:url";
import test from "node:test";

const bridge = await readFile(
  new URL(
    "../src-tauri/src/infrastructure/mcp_market_cli.cjs",
    import.meta.url,
  ),
  "utf8",
);
const pnpm = fileURLToPath(
  new URL("./fixtures/mcp-market-pnpm.cjs", import.meta.url),
);
async function run(args, credentials = {}) {
  const child = spawn(process.execPath, ["-e", bridge], {
    stdio: ["pipe", "pipe", "pipe"],
  });
  const deadline = setTimeout(() => child.kill(), 10_000);
  let stdout = "",
    stderr = "";
  child.stdout.on("data", (chunk) => {
    stdout += chunk;
  });
  child.stderr.on("data", (chunk) => {
    stderr += chunk;
  });
  child.stdin.end(JSON.stringify({ pnpm, args, ...credentials }));
  try {
    await new Promise((resolve, reject) => {
      child.on("error", reject);
      child.on("close", resolve);
    });
    assert.equal(stderr, "");
    return JSON.parse(stdout);
  } finally {
    clearTimeout(deadline);
  }
}

test("registration virtualizes credential files and returns credentials only on the private pipe", async () => {
  const result = await run(["register"]);
  assert.equal(result.ok, true);
  assert.equal(result.credentials.clientId, "fixture-id");
  assert.equal(result.credentials.clientSecret, "fixture-secret");
});
test("M2M refresh does not forward access tokens", async () => {
  assert.deepEqual(await run(["auth", "refresh"]), { ok: true, data: null });
});
test("401 and 429 become stable errors and raw stderr is discarded", async () => {
  assert.deepEqual(await run(["mcp", "view", "unauthorized"]), {
    ok: false,
    error: "auth_required",
  });
  assert.deepEqual(await run(["mcp", "view", "rate-limited"]), {
    ok: false,
    error: "rate_limited",
  });
});
test("classification and search parameters are passed as arguments, without shell evaluation", async () => {
  const args = [
    "mcp",
    "search",
    "--category=Health & Wellness",
    "--q=$(echo should-not-run)",
    "--page",
    "2",
    "--page-size",
    "100",
    "--output",
    "json",
  ];
  const result = await run(args, {
    clientId: "fixture-id",
    clientSecret: "fixture-secret",
  });
  assert.deepEqual(result.data.args.slice(2), args);
  assert.equal(result.data.clientPresent, true);
});
test("malformed and oversized responses cannot become successful empty lists", async () => {
  assert.deepEqual(await run(["mcp", "view", "invalid-json"]), {
    ok: false,
    error: "invalid_response",
  });
  assert.deepEqual(await run(["mcp", "view", "oversized"]), {
    ok: false,
    error: "response_too_large",
  });
});
