// Emit source locations, never JSX text, form values or runtime data.
import { readFileSync, readdirSync } from "node:fs";
import postcss from "postcss";
import { parseAst } from "vite";

const files = readdirSync("src", { recursive: true }).filter(file =>
  /\.(css|tsx)$/.test(file) && !/\.(test|spec)\.tsx$/.test(file),
).map(file => "src/" + file.replaceAll("\\", "/")).sort();

const rules = [];
const declarations = new Map();
const components = new Map();
function collect(map, key, value) {
  if (!map.has(key)) map.set(key, []);
  map.get(key).push(value);
}

function scanStyle(path, source) {
  postcss.parse(source, { from: path }).walkRules(rule => {
    if (rule.parent.name?.endsWith("keyframes")) return;
    const props = rule.nodes.filter(n => n.type === "decl")
      .map(n => n.prop + ": " + n.value + (n.important ? " !important" : ""));
    if (!props.length) return;
    const id = rules.push({ path, line: rule.source.start.line, selector: rule.selector, props }) - 1;
    // Preserve declaration order. Identical blocks are leads, not proof of equal behavior.
    if (props.length >= 2) collect(declarations, props.join("; "), id);
  });
}

function scanJsx(path, source) {
  const tree = parseAst(source, { lang: "tsx", jsx: true }, path);
  let line = 1;
  let offset = 0;
  function visit(node) {
    if (!node || typeof node !== "object") return;
    if (node.type === "JSXOpeningElement") {
      const tag = source.slice(node.name.start, node.name.end);
      const label = key => node.attributes.find(a => a.name?.name === key)?.value?.value;
      const className = label("className");
      while (offset < node.start) if (source[offset++] === "\n") line++;
      collect(components, tag, { path, line, className, label: label("aria-label") });
    }
    for (const child of Object.values(node)) {
      if (Array.isArray(child)) child.forEach(visit);
      else if (child?.type) visit(child);
    }
  }
  visit(tree);
}

for (const path of files) {
  const source = readFileSync(path, "utf8");
  if (path.endsWith(".css")) scanStyle(path, source);
  else scanJsx(path, source);
}
const duplicates = [...declarations.values()].filter(ids => ids.length > 1)
  .sort((a, b) => b.length - a.length);
console.log(JSON.stringify({ files, rules, duplicates, components: Object.fromEntries(components) }));
