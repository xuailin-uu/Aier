import assert from "node:assert/strict";
import { execFile } from "node:child_process";
import { tmpdir } from "node:os";
import { isAbsolute } from "node:path";
import { test } from "node:test";
import { promisify } from "node:util";
import suite from "./cases.json" with { type: "json" };

const exec = promisify(execFile);
const baseline = Object.entries(suite.cases).filter(([, question]) => question.host);

test("当前桌面宿主 T010/T011", { timeout: 180_000 }, async (t) => {
  assert.equal(process.platform, "win32", "Desktop cases require the Windows test host");
  assert.match(tmpdir(), /^D:\\DeveloperToolbox(?:\\|$)/i, "Load the Windows build environment before running this fixture");
  const binary = process.env.TOOLBOX_MEMORY_BASELINE_BIN;
  assert.ok(binary && isAbsolute(binary), "Set TOOLBOX_MEMORY_BASELINE_BIN to the fresh Rust library test executable");
  const env = { ...process.env, LANGSMITH_TRACING: "false", LANGCHAIN_TRACING_V2: "false" };
  for (const key of Object.keys(env)) {
    if (/^(?:(?:https?|all)_proxy|NODE_OPTIONS|TOOLS_DESKTOP_TEST_PYTHON_BASELINE)$/i.test(key)) delete env[key];
  }
  const cases = [...new Set(baseline.map(([, question]) => question.host))];
  const { stdout } = await exec(binary, ["--list"], { env, windowsHide: true, timeout: 10_000 });
  const tests = stdout.split(/\r?\n/u).map((line) => line.replace(/: test$/u, ""));
  for (const name of cases) {
    const ids = baseline.filter(([, question]) => question.host === name).map(([id]) => id);
    await t.test(`${ids.join("/")} ${name}`, async () => {
      const found = tests.filter((path) => path.endsWith(`::${name}`));
      assert.equal(found.length, 1, `Expected exactly one desktop test for ${name}`);
      const outcome = await exec(binary, [found[0], "--exact", "--include-ignored", "--test-threads=1"], {
        env, windowsHide: true, timeout: 40_000,
      }).catch((error) => assert.fail(`${error.message}\n${error.stdout}\n${error.stderr}`));
      assert.ok(outcome.stdout.includes(`test ${found[0]} ... ok`), outcome.stdout);
      assert.ok(outcome.stdout.includes("1 passed; 0 failed"), outcome.stdout);
    });
  }
});
