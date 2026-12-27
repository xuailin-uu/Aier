// Regenerate after an icon or token update. Uses the same pinned pnpm Playwright as check:tabs.
// Run from the repository root with this file as the node entry. No network or server is used.
import assert from "node:assert/strict";
import { existsSync, readFileSync, readdirSync, writeFileSync } from "node:fs";
import { delimiter, join, resolve } from "node:path";
import { pathToFileURL } from "node:url";
import { build } from "vite";
import { lobeModelIndex } from "../../../../../../scripts/lobe-model-index.ts";

const dir = import.meta.dirname;
const entry = process.env.PATH.split(delimiter)
  .map(base => join(base, "..", "playwright", "index.mjs")).find(existsSync);
assert.ok(entry, "Use pnpm --package=playwright@1.62.1 dlx -c with this Node script");
const { chromium } = await import(pathToFileURL(entry).href);
const fs = file => readFileSync(file, "utf8");
const tokens = fs("src/styles/tokens.css");
const shadow = tokens.match(/--shadow-dialog:\s*0 18px 48px ([^;]+);/);
assert.ok(shadow, "Update the native dialog shadow geometry for this token");
const fields = {
  panel: "tray-panel-background", foreground: "popover-foreground", subtle: "muted-foreground",
  hover: "tray-task-hover", active: "tray-task-active", icon_hover: "split-pane-button-hover",
  ring: "tray-task-ring", focus: "ring", approval: "tray-task-approval", input: "tray-task-input",
  stop: "tray-task-stop", border: "border", muted: "muted", primary: "primary",
  primary_hover: "primary-hover", primary_text: "primary-foreground", overlay: "overlay",
  cancel_text: "dialog-cancel-foreground", cancel_border: "dialog-cancel-border",
  confirm_text: "dialog-action-foreground", confirm: "dialog-delete-background",
  initial: "accent", initial_text: "accent-foreground", kimi: "settings-brand-dark-surface",
  thumb: "ui-scrollbar-thumb", thumb_hover: "ui-scrollbar-thumb-hover", thumb_down: "ui-scrollbar-thumb-active",
  ...Object.fromEntries(Array.from({ length: 5 }, (_, i) => ["avatar" + i, "ai-chat-subagent-avatar-color-" + (i + 1)])),
};
const expressions = Object.fromEntries(Object.entries(fields).map(([k,v]) => [k, "var(--" + v + ")"]));
for (const name of ["input", "approval"]) {
  expressions[name + "_panel"] = "color-mix(in oklab, var(--tray-task-" + name + ") 9%, var(--tray-panel-background))";
}
expressions.shadow = shadow[1];
expressions.confirm_hot = "color-mix(in oklab, var(--dialog-delete-background) 90%, #000)";
const glyphs = ["Bot", "Box", "MessageCircleQuestion", "Monitor", "Pause", "Play", "Plus", "Power", "Settings", "ShieldCheck", "Square"];
const fills = glyphs.map(name => ["Pause", "Play", "Square"].includes(name) ? "currentColor" : "none");
const base = "node_modules/@lobehub/icons/es/";
const brands = readdirSync(base).filter(name => existsSync(base + name + "/components/Avatar.js"))
  .sort((a,b) => a.localeCompare(b, "en", { numeric: true }));
const imports = brands.map((name, i) => {
  const path = base + name + "/components/";
  return "import I" + i + " from " + JSON.stringify(resolve(path + (existsSync(path + "Color.js") ? "Color" : "Avatar") + ".js")) + ";";
});
const index = lobeModelIndex();
index.configResolved({ root: process.cwd() });
const rules = JSON.parse(index.load.call({ addWatchFile() {} }, "\0virtual:lobe-model-index").replace("export default ", ""));
const id = resolve("native-tray-icons.js");
const source = [
  'import {createElement} from "react";',
  'import {renderToStaticMarkup} from "react-dom/server";',
  'import {' + glyphs.join(",") + '} from "lucide-react";',
  ...imports,
  'window.icons = [' + glyphs.join(",") + ',' + brands.map((_,i) => "I" + i).join(",") + '].map((Icon, i) =>',
  '  renderToStaticMarkup(createElement(Icon, { size: 36, fill: ' + JSON.stringify(fills) + '[i] })));',
].join("\n");
const built = await build({
  configFile: false, envFile: false, logLevel: "error",
  plugins: [{ name: "tray-assets", resolveId(path) { if (path === id) return id; }, load(path) { if (path === id) return source; } }],
  build: { write: false, minify: false, rolldownOptions: { input: id, output: { codeSplitting: false } } },
});
const browser = await chromium.launch(process.platform === "win32" ? { channel: "msedge" } : {});
try {
  const page = await browser.newPage();
  page.on("pageerror", err => console.error(err));
  await page.route("**/*", route => route.abort());
  await page.addStyleTag({ content: tokens });
  await page.addScriptTag({ content: built.output.find(f => f.type === "chunk" && f.isEntry).code });
  const colors = await page.evaluate(expressions => {
    const probe = document.body.appendChild(document.createElement("div"));
    const ctx = document.createElement("canvas").getContext("2d", { willReadFrequently: true });
    return ["light", "dark"].map(theme => {
      document.documentElement.dataset.theme = theme;
      return Object.fromEntries(Object.entries(expressions).map(([name,value]) => {
        probe.style.color = value;
        ctx.clearRect(0,0,1,1);
        ctx.fillStyle = getComputedStyle(probe).color;
        ctx.fillRect(0,0,1,1);
        const [r,g,b,a] = ctx.getImageData(0,0,1,1).data;
        return [name, [a,r,g,b].map(n => n.toString(16).padStart(2,"0")).join("")];
      }));
    });
  }, expressions);
  const tiles = await page.evaluate(async () => {
    const canvas = document.createElement("canvas");
    canvas.width = canvas.height = 36;
    const ctx = canvas.getContext("2d", { willReadFrequently: true });
    const tile = document.createElement("div");
    const result = [];
    for (const [i,html] of window.icons.entries()) {
      tile.innerHTML = html;
      const svg = tile.querySelector("svg");
      if (!svg) throw new Error("No SVG in tile " + i);
      svg.setAttribute("xmlns","http://www.w3.org/2000/svg");
      const wrapper = tile.firstElementChild;
      const inner = wrapper !== svg;
      svg.style.color = wrapper.style.color || "black";
      const scale = inner ? Number(svg.style.transform.match(/scale\(([\d.]+)\)/)?.[1] ?? 1) : 1;
      svg.style.transform = "";
      const image = new Image();
      image.src = "data:image/svg+xml;charset=utf-8," + encodeURIComponent(svg.outerHTML);
      await image.decode();
      ctx.clearRect(0,0,36,36);
      if (inner) {
        ctx.fillStyle = wrapper.style.background;
        ctx.beginPath();
        ctx.arc(18,18,18,0,2*Math.PI);
        ctx.fill();
      }
      ctx.drawImage(image, 18*(1-scale), 18*(1-scale), 36*scale, 36*scale);
      if (!ctx.getImageData(0,0,36,36).data.some((v,j) => j%4===3 && v>0)) throw new Error("Empty tile " + i);
      result.push(canvas.toDataURL().split(",")[1]);
    }
    return result;
  });
  const names = [...glyphs.map(n => "@" + n), ...brands];
  assert.equal(tiles.length, names.length);
  const images = tiles.map(b => Buffer.from(b, "base64"));
  const offsets = [0];
  for (const image of images) offsets.push(offsets.at(-1) + image.length);
  const palette = ["// Generated by assets.mjs from src/styles/tokens.css. Values are ARGB.", "#[derive(Clone, Copy)]", "pub(super) struct Colors {",
    ...Object.keys(expressions).map(key => "    pub " + key + ": u32,"), "}", "",
    ...colors.flatMap((values, i) => ["pub(super) const " + (i ? "DARK" : "LIGHT") + ": Colors = Colors {",
      ...Object.entries(values).map(([name,rgb]) => "    " + name + ": 0x" + rgb + ","), "};", ""]),
  ];
  const files = {
    "palette.rs": Buffer.from(palette.join("\n")),
    "icons.json": Buffer.from(JSON.stringify({ names, offsets, rules }) + "\n"),
    "icons.bin": Buffer.concat(images),
    "icons.LICENSE": Buffer.from(["lucide-react","@lobehub/icons","boring-avatars"].map(name => name + "\n" + fs("node_modules/" + name + "/LICENSE")).join("\n")),
  };
  for (const [file, data] of Object.entries(files)) {
    const path = join(dir,file);
    if (process.argv.includes("--check")) assert(readFileSync(path).equals(data), file + " is out of date");
    else writeFileSync(path,data);
    console.log(file, data.length);
  }
} finally {
  await browser.close();
}
