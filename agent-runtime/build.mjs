import { build } from "esbuild";
import { copyFile, mkdir, readFile, readdir, writeFile } from "node:fs/promises";
import { createHash } from "node:crypto";
import { fileURLToPath } from "node:url";
import path from "node:path";

const base = fileURLToPath(new URL(".", import.meta.url));
const out = path.join(base, "dist");
await mkdir(out, { recursive: true });
const { metafile } = await build({ absWorkingDir: base, entryPoints: ["src/main.ts"], bundle: true, metafile: true, platform: "node",
  target: "node24", format: "esm", outfile: path.join(out, "runtime.mjs"),
  banner: { js: 'import {createRequire as __nodeRequire} from "node:module"; const require = __nodeRequire(import.meta.url);' },
  legalComments: "linked", logLevel: "warning" });
const packages = new Set();
for (const input of Object.keys(metafile.inputs)) {
  const normalized = path.resolve(base, input).replaceAll("\\", "/");
  const pkg = normalized.match(/^(.*\/node_modules\/(?:@[^/]+\/)?[^/]+)\//);
  if (pkg) packages.add(pkg[1]);
}
const notices = [await readFile(path.join(base, "licenses/node-24.18.0.txt"), "utf8")];
for (const dir of [...packages].sort()) {
  const manifest = JSON.parse(await readFile(path.join(dir, "package.json"), "utf8"));
  notices.push(manifest.name + "@" + manifest.version + " (" + manifest.license + ")");
  for (const name of (await readdir(dir)).filter(name => /^(licen[sc]e|copying|notice)(\.|$)/i.test(name)).sort()) {
    notices.push(await readFile(path.join(dir, name), "utf8"));
  }
}
await writeFile(path.join(out, "THIRD-PARTY-LICENSES.txt"), notices.join("\n\n"));
if (process.platform === "win32") {
  const binary = path.join(base, "node_modules/node-win-x64/bin/node.exe");
  const sha = createHash("sha256").update(await readFile(binary)).digest("hex");
  // nodejs.org/dist/v24.18.0/SHASUMS256.txt, win-x64/node.exe.
  if (sha !== "9a4eb5f1c29c6a2e93852ead46b999e284a6a5ca8bab4d4e241d587d025a52de") throw Error("Unexpected Node executable");
  const destination = path.join(out, "node.exe");
  let installed;
  try { installed = createHash("sha256").update(await readFile(destination)).digest("hex"); }
  catch (error) { if (error.code !== "ENOENT") throw error; }
  if (installed !== sha) await copyFile(binary, destination);
} else {
  await copyFile(process.execPath, path.join(out, "node"));
}
