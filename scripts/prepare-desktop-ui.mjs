import { createHash } from "node:crypto";
import { readFile, readdir, stat, writeFile, rename } from "node:fs/promises";
import { spawn } from "node:child_process";
import { dirname, join, resolve } from "node:path";
import { fileURLToPath } from "node:url";

const root = resolve(dirname(fileURLToPath(import.meta.url)), "..");
const output = join(root, "dist-desktop");
const stamp = join(output, ".source-fingerprint.json");
const started = performance.now();
const files = [];
async function collect(directory) {
  for (const entry of await readdir(join(root, directory), { withFileTypes: true })) {
    const relative = join(directory, entry.name);
    if (entry.isSymbolicLink()) throw new Error("Frontend source symlinks are not supported by the desktop build cache");
    if (entry.isDirectory()) await collect(relative);
    else if (entry.isFile()) files.push(relative);
    if (files.length > 4096) throw new Error("Frontend fingerprint exceeds the 4096-file budget");
  }
}
await collect("src"); await collect("public"); await collect("patches");
files.push("index.html", "package.json", "pnpm-lock.yaml", "pnpm-workspace.yaml", "vite.config.ts",
  "tsconfig.json", "tsconfig.app.json", "tsconfig.node.json", "scripts/scope-cloud-editors.ts", "scripts/prepare-desktop-ui.mjs",
  "scripts/settings-search-index.ts", "scripts/lobe-model-index.ts", "agent-runtime/src/runtime-parameters.json");
const hash = createHash("sha256").update(`desktop-ui-v1:${process.platform}:${process.arch}:${process.version}`);
let bytes = 0;
for (const file of files.sort()) {
  const content = await readFile(join(root, file)); bytes += content.length;
  if (bytes > 128 * 1024 * 1024) throw new Error("Frontend fingerprint exceeds the 128 MiB source budget");
  hash.update(file.replaceAll("\\", "/")).update("\0").update(content).update("\0");
}
const fingerprint = hash.digest("hex");
let reusable = false;
try {
  const saved = JSON.parse(await readFile(stamp, "utf8"));
  const html = await readFile(join(output, "index.html"), "utf8");
  reusable = saved.version === 1 && saved.fingerprint === fingerprint && html.includes('name="toolbox-ui-mode" content="bundled"');
  const manifest = JSON.parse(await readFile(join(output, ".vite", "manifest.json"), "utf8"));
  const artifacts = new Set(Object.values(manifest).flatMap(entry => [entry.file, ...(entry.css ?? []), ...(entry.assets ?? [])]));
  if (artifacts.size > 8192) reusable = false;
  if (reusable) for (const artifact of artifacts) {
    const path = resolve(output, artifact);
    if (!path.startsWith(output + (process.platform === "win32" ? "\\" : "/")) || !(await stat(path)).isFile()) { reusable = false; break; }
  }
} catch { reusable = false; }
if (!reusable) {
  if (!process.env.npm_execpath) throw new Error("Run desktop:prepare with the project's pinned pnpm");
  const code = await new Promise((resolveExit, reject) => {
    const child = spawn(process.execPath, [process.env.npm_execpath, "build", "--mode", "desktop", "--outDir", "dist-desktop"], { cwd: root, stdio: "inherit", windowsHide: true });
    child.once("error", reject); child.once("exit", resolveExit);
  });
  if (code !== 0) process.exit(typeof code === "number" ? code : 1);
  const temporary = stamp + ".tmp";
  await writeFile(temporary, JSON.stringify({ version: 1, fingerprint }), "utf8");
  await rename(temporary, stamp);
}
console.log(JSON.stringify({ target: "app::performance", stage: "frontend_prepare", cached: reusable, durationMs: Math.round(performance.now() - started), files: files.length, sourceBytes: bytes }));
