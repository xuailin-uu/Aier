import { readdirSync, readFileSync } from "node:fs";
import { resolve } from "node:path";
import { fileURLToPath } from "node:url";
import { parseSync } from "vite";
import postcss from "postcss";

const dropdown = "src/components/ui/DropdownMenu.tsx";
const select = "src/components/ui/Select.tsx";
const originals = { DropdownMenu: dropdown, Select: select };
const classTokens = node => {
  const attr = node.openingElement.attributes.find(a => a.name?.name === "className");
  const expr = attr?.value?.expression ?? attr?.value;
  const args = expr?.type === "CallExpression" ? expr.arguments : [expr];
  return args.flatMap(arg => typeof arg?.value === "string" ? arg.value.split(/\s+/) : []);
};
const elements = node => node?.children.filter(child => child.type === "JSXElement") ?? [];

export function lintSingleSelect(path, source) {
  const { program, errors } = parseSync(path, source);
  if (errors.length) throw new Error(path + ": " + errors[0].message);
  const issues = [];
  const report = (node, message) => issues.push(path + ":" + source.slice(0, node.start).split("\n").length + " " + message);
  const tag = node => node && source.slice(node.openingElement.name.start, node.openingElement.name.end);
  const aliases = new Map();
  const radixNamespaces = new Set();
  const expected = path === dropdown ? "DropdownMenuPrimitive.RadioItem" : path === select ? "SelectPrimitive.Item" : null;
  let wrappers = 0;
  for (const declaration of program.body) {
    if (declaration.type !== "ImportDeclaration" || declaration.importKind === "type") continue;
    const module = declaration.source.value;
    for (const item of declaration.specifiers) {
      if (item.importKind === "type") continue;
      const name = item.imported?.name;
      if (name) aliases.set(item.local.name, name);
      if (module === "radix-ui" && item.type === "ImportNamespaceSpecifier") radixNamespaces.add(item.local.name);
      if ((module === "radix-ui" && Object.hasOwn(originals, name) && originals[name] !== path) ||
          /^@radix-ui\/react-(dropdown-menu|select)$/.test(module)) {
        report(item, "单选下拉须复用公共 DropdownMenu 或 Select，禁止直接引入底层组件");
      }
    }
  }
  function visit(node) {
    if (node.type === "JSXElement") {
      const name = tag(node);
      const component = aliases.get(name) ?? name.split(".").at(-1);
      const attr = key => node.openingElement.attributes.find(a => a.name?.name === key);
      const role = attr("role")?.value;
      const [namespace, primitive] = name.split(".");
      if ((radixNamespaces.has(namespace) && Object.hasOwn(originals, primitive)) ||
          name === "select" || (role?.expression ?? role)?.value === "menuitemradio" ||
          (component === "RadioItem" && path !== dropdown)) {
        report(node, "单选下拉须使用公共 SelectItem 或 DropdownMenuRadioItem");
      }
      if (["DropdownMenuRadioItem", "SelectItem"].includes(component) &&
          (attr("indicator") || classTokens(node).some(t => /^(?:flex-row-reverse|justify-end|text-right)$/.test(t)))) {
        report(node, "禁止覆盖公共单选项的左侧文本和右侧对勾");
      }
      if (name === expected) {
        wrappers++;
        const row = classTokens(node);
        const [box] = elements(node);
        const [indicator] = elements(box);
        const [check] = elements(indicator);
        const mark = box ? classTokens(box) : [];
        if (!row.includes("pr-8") || !row.includes("pl-2") || row.includes("flex-row-reverse") ||
            !mark.includes("absolute") || !mark.includes("right-2") || mark.some(t => t.startsWith("left-")) ||
            tag(indicator) !== name.split(".")[0] + ".ItemIndicator" || tag(check) !== "Check" ||
            !classTokens(check).includes("size-4") || elements(indicator).length !== 1) {
          report(node, "公共单选项须左侧文本、右侧 8px 放置 16px Check，右内边距 32px");
        }
      }
    }
    for (const child of Object.values(node)) {
      if (Array.isArray(child)) {
        for (const entry of child) if (entry?.type) visit(entry);
      } else if (child?.type) visit(child);
    }
  }
  visit(program);
  if (expected && wrappers !== 1) report(program, "缺少唯一的公共单选项实现 " + expected);
  return issues;
}

// Active filters must stay neutral even when the menu is expanded or a filter persists.
export function lintFilterColors(css, tokens) {
  const issues = [];
  const path = "src/features/ai-chat/team/team-room.css";
  const token = "--team-filter-active-foreground";
  const values = [];
  postcss.parse(tokens).walkDecls(token, decl => values.push(decl.value));
  if (!values.length || values.some(value => value !== "var(--foreground)")) {
    issues.push("src/styles/tokens.css " + token + " 必须使用中性正文色");
  }
  const states = new Set(["aria-expanded", "aria-pressed", ":active"]);
  postcss.parse(css, { from: path }).walkRules(rule => {
    if (!rule.selector.includes(".team-task-layout") || !rule.selector.includes("dropdown-menu-trigger")) return;
    const props = new Map(rule.nodes.filter(n => n.type === "decl").map(n => [n.prop, n.value]));
    if (props.get("color") !== "var(" + token + ")" || props.get("background") !== "var(--split-pane-item-selected)") {
      issues.push(path + ":" + rule.source.start.line + " 任务筛选按钮必须使用中性前景和分栏选中背景");
    } else {
      for (const state of states) if (rule.selector.includes(state)) states.delete(state);
    }
  });
  if (states.size) issues.push(path + " 缺少任务筛选按钮的中性状态 " + [...states].join(", "));
  return issues;
}

if (process.argv[1] && resolve(process.argv[1]) === fileURLToPath(import.meta.url)) {
  const files = readdirSync("src", { recursive: true }).filter(file => /\.[jt]sx?$/.test(file));
  const issues = lintFilterColors(readFileSync("src/features/ai-chat/team/team-room.css", "utf8"),
    readFileSync("src/styles/tokens.css", "utf8"));
  for (const file of files) {
    const path = "src/" + file.replaceAll("\\", "/");
    const source = readFileSync(path, "utf8");
    if (/radix-ui|[Rr]adioItem|SelectItem|menuitemradio|<select\b/.test(source) || [dropdown, select].includes(path)) {
      issues.push(...lintSingleSelect(path, source));
    }
  }
  if (issues.length) {
    console.error(issues.join("\n"));
    process.exitCode = 1;
  } else console.log("单选下拉检查通过，共扫描 " + files.length + " 个源文件");
}
