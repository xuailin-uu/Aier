// The official CLI has no secure-store option. Virtualize only its credential files;
// the parent receives credentials over a private pipe and protects them with DPAPI.
const { spawn } = require("node:child_process");
const limit = 16 * 1024 * 1024;
const packageName = "@lobehub/market-cli@0.0.41";

const preload = `
import fs from 'node:fs';
import fsp from 'node:fs/promises';
import { syncBuiltinESMExports } from 'node:module';
import { homedir } from 'node:os';
import { join } from 'node:path';
const dir = join(homedir(), '.lobehub-market');
const credentialFile = join(dir, 'credentials.json');
const sensitive = p => String(p) === dir || String(p).startsWith(dir + (process.platform === 'win32' ? '\\\\' : '/'));
const exists = fs.existsSync;
fs.existsSync = p => sensitive(p) ? String(p) === dir : exists(p);
for (const name of ['readFileSync', 'writeFileSync', 'mkdirSync', 'rmSync']) {
 const original = fs[name];
 fs[name] = (p, ...args) => { if (sensitive(p)) throw new Error('Market credential disk access disabled'); return original(p, ...args); };
}
for (const name of ['readFile', 'writeFile', 'mkdir', 'rm']) {
 const original = fsp[name];
 fsp[name] = async (p, ...args) => {
  if (String(p) === credentialFile && name === 'writeFile') {
   process.stdout.write('MARKET_PRIVATE_CREDENTIALS:' + Buffer.from(String(args[0])).toString('base64') + '\\n');
   return;
  }
  if (sensitive(p)) throw new Error('Market credential disk access disabled');
  return original(p, ...args);
 };
}
syncBuiltinESMExports();
const originalFetch = globalThis.fetch;
globalThis.fetch = async (...args) => {
 const response = await originalFetch(...args);
 if (response.status >= 400) process.stdout.write('MARKET_HTTP_STATUS:' + response.status + '\\n');
 return response;
};
`;

function classify(statuses, text) {
  if (
    statuses.includes(401) ||
    /invalid_token|invalid_client|No credentials found/.test(text)
  )
    return "auth_required";
  if (statuses.includes(403)) return "forbidden";
  if (statuses.includes(404)) return "not_found";
  if (statuses.includes(429)) return "rate_limited";
  if (
    statuses.some((s) => s >= 500) ||
    /fetch failed|ECONN|ETIMEDOUT|ENOTFOUND|timeout/i.test(text)
  )
    return "unavailable";
  return "cli_failed";
}

function execute(input) {
  return new Promise((resolve) => {
    // No shell: both the executable and pnpm script are resolved by the Rust host.
    const env = {
      ...process.env,
      NODE_OPTIONS:
        "--max-old-space-size=256 --v8-pool-size=2 --import=data:text/javascript;base64," +
        Buffer.from(preload).toString("base64"),
      MARKET_BASE_URL: "https://market.lobehub.com",
      MARKET_CLIENT_ID: input.clientId || "",
      MARKET_CLIENT_SECRET: input.clientSecret || "",
      UV_THREADPOOL_SIZE: "2",
      CI: "true",
      NO_COLOR: "1",
    };
    const child = spawn(
      process.execPath,
      [input.pnpm, "dlx", packageName, ...input.args],
      {
        shell: false,
        windowsHide: true,
        stdio: ["ignore", "pipe", "pipe"],
        env,
      },
    );
    const outputChunks = [],
      errorChunks = [];
    let outputBytes = 0,
      errorBytes = 0,
      oversized = false;
    child.stdout.on("data", (chunk) => {
      if (outputBytes + chunk.length > limit || outputChunks.length >= 4096) {
        oversized = true;
        child.kill();
        return;
      }
      outputBytes += chunk.length;
      outputChunks.push(chunk);
    });
    child.stderr.on("data", (chunk) => {
      if (errorBytes + chunk.length > 65536 || errorChunks.length >= 1024) {
        oversized = true;
        child.kill();
        return;
      }
      errorBytes += chunk.length;
      errorChunks.push(chunk);
    });
    child.on("error", () => resolve({ ok: false, error: "runtime_missing" }));
    child.on("close", (code) => {
      if (oversized) return resolve({ ok: false, error: "response_too_large" });
      const stdout = Buffer.concat(outputChunks, outputBytes);
      const stderr = Buffer.concat(errorChunks, errorBytes);
      const statuses = [];
      let credentials;
      const json = stdout
        .toString("utf8")
        .split(/\r?\n/)
        .filter((line) => {
          if (line.startsWith("MARKET_HTTP_STATUS:")) {
            statuses.push(Number(line.split(":")[1]));
            return false;
          }
          if (line.startsWith("MARKET_PRIVATE_CREDENTIALS:")) {
            try {
              credentials = JSON.parse(
                Buffer.from(line.slice(27), "base64").toString("utf8"),
              );
            } catch {}
            return false;
          }
          return true;
        })
        .join("\n");
      if (code !== 0)
        return resolve({
          ok: false,
          error: classify(statuses, stderr.toString("utf8")),
        });
      try {
        const data = JSON.parse(json);
        if (input.args[0] === "register") {
          if (!credentials?.clientId || !credentials?.clientSecret)
            return resolve({ ok: false, error: "invalid_response" });
          resolve({ ok: true, credentials });
        } else if (input.args[0] === "auth") {
          // auth refresh prints an access token. It must never leave this child.
          resolve({ ok: true, data: null });
        } else resolve({ ok: true, data });
      } catch {
        resolve({ ok: false, error: "invalid_response" });
      } finally {
        stdout.fill(0);
        stderr.fill(0);
        for (const chunk of [...outputChunks, ...errorChunks]) chunk.fill(0);
      }
    });
  });
}

let input = "";
process.stdin.setEncoding("utf8");
process.stdin.on("data", (chunk) => {
  input += chunk;
  if (Buffer.byteLength(input) > 32768) process.exit(1);
});
process.stdin.on("end", async () => {
  try {
    const request = JSON.parse(input);
    input = "";
    const result = await execute(request);
    process.stdout.write(JSON.stringify(result));
  } catch {
    process.stdout.write(JSON.stringify({ ok: false, error: "cli_failed" }));
  }
});
