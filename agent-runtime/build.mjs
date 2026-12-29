import { build } from "esbuild";
import { copyFile, mkdir, readFile, readdir, rename, rm, writeFile } from "node:fs/promises";
import { createRequire } from "node:module";
import { gunzipSync } from "node:zlib";
import { createHash } from "node:crypto";
import { fileURLToPath } from "node:url";
import path from "node:path";

const base = fileURLToPath(new URL(".", import.meta.url));
const out = path.join(base, "dist");
const require = createRequire(import.meta.url);
const skillsDir = path.dirname(require.resolve("skills/package.json"));
await mkdir(out, { recursive: true });
const { metafile } = await build({ absWorkingDir: base,
  entryPoints: { runtime: "src/main.ts", "skills-cli/bin/cli": "src/skills-entry.mjs" },
  bundle: true, metafile: true, platform: "node",
  alias: { "toolbox-skills-upstream": path.join(skillsDir, "dist/_chunks/remove.mjs") },
  plugins: [{
    name: "local-tokenizer-ranks",
    setup(build) {
      build.onLoad({ filter: /[\\/]@langchain[\\/]core[\\/]dist[\\/]utils[\\/]tiktoken\.js$/ }, async ({ path }) => {
        const source = await readFile(path, "utf8");
        const remote = 'caller.fetch(`https://tiktoken.pages.dev/js/${encoding}.json`).then((res) => res.json()).then((data) => new Tiktoken(data))';
        if (!source.includes(remote)) throw new Error("Recheck the pinned LangChain tokenizer loader");
        // The desktop can use a loopback model with no network. Keep the SDK's cache and encoding selection.
        return { loader: "js", contents: source.replace(remote,
          'import("js-tiktoken").then(({ getEncoding }) => getEncoding(encoding))') };
      });
    },
  }, {
    name: "desktop-skill-sources",
    setup(build) {
      build.onLoad({ filter: /[\\/]skills[\\/]dist[\\/]_chunks[\\/]remove\.mjs$/ }, async ({ path }) => {
        const contents = await readFile(path, "utf8");
        const protocols = 'const ALLOWED_GIT_PROTOCOLS = "https:http:ssh:git:file";';
        const archiveFallback = /\b(function isHostedArtifactUrl\(input\) \{[\s\S]*?)\n\t\treturn false;\n\t\} catch/;
        const registryLookup = 'await resolveWellKnownSkills(parsed.url, includeInternal) || await resolveSkills';
        if (![protocols, registryLookup].every(pattern => contents.includes(pattern))
            || !archiveFallback.test(contents)) {
          throw new Error("Recheck the pinned skills source adapter");
        }
        // Keep Git submodules away from host files. Local packages are staged by Rust.
        const patched = contents.replace(protocols, 'const ALLOWED_GIT_PROTOCOLS = "https:http:ssh:git";')
          .replace(archiveFallback, (_, body) => body + "\n\t\t" +
            String.raw`return /\.(md|zip|tar|tar\.gz|tgz)$/i.test(parsed.pathname);` + "\n\t} catch")
          // A missing scoped index may be an explicit artifact URL. Ignore only
          // this diagnostic so archive and integrity failures still reach the caller.
          .replace(registryLookup, `await resolveWellKnownSkills(parsed.url, includeInternal).catch(error => {
            if (diagnostics.SKILLS_WELLKNOWN_SCOPE_NOT_FOUND.is(error)) return null;
            throw error;
          }) || await resolveSkills`);
        return { loader: "js", contents: patched };
      });
    },
  }, {
    name: "deepagents-permission-probe",
    setup(build) {
      build.onLoad({ filter: /[\\/]deepagents[\\/]dist[\\/]src-[^\\/]+\.js$/ }, async ({ path }) => {
        const contents = await readFile(path, "utf8");
        // The pinned SDK probes /proc at import time. Respect the existing Node
        // permission boundary; the desktop supplies its own filesystem backend.
        return { loader: "js", contents: contents.replace("fs.existsSync(PROC_FD)",
          '(!process.permission || process.permission.has("fs.read", PROC_FD)) && fs.existsSync(PROC_FD)') };
      });
    },
  }],
  target: "node24", format: "esm", outdir: out, outExtension: { ".js": ".mjs" },
  banner: { js: 'import {createRequire as __nodeRequire} from "node:module"; const require = __nodeRequire(import.meta.url);' },
  legalComments: "linked", logLevel: "warning" });
const packages = new Set();
for (const input of Object.keys(metafile.inputs)) {
  const normalized = path.resolve(base, input).replaceAll("\\", "/");
  const pkg = normalized.match(/^(.*\/node_modules\/(?:@[^/]+\/)?[^/]+)\//);
  if (pkg) packages.add(pkg[1]);
}
await copyFile(path.join(skillsDir, "package.json"), path.join(out, "skills-cli/package.json"));
const cliNotices = gunzipSync(await readFile(path.join(skillsDir, "dist/THIRD-PARTY-LICENSES.md.gz")));
const notices = [await readFile(path.join(base, "licenses/node-24.18.0.txt"), "utf8"), cliNotices.toString("utf8")];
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
  const temporary = path.join(out, ".node-" + process.pid);
  try {
    await copyFile(process.execPath, temporary);
    await rename(temporary, path.join(out, "node"));
  } finally {
    await rm(temporary, { force: true });
  }
}
