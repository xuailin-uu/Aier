import { readFileSync } from "node:fs";
import { resolve } from "node:path";
import { parseSync, Visitor, type ESTree, type Plugin } from "vite";

const moduleName = "virtual:settings-search-index";
const sources: Record<string, string[]> = {
  "/settings/appearance": ["../../routes/SettingsPage.tsx"],
  "/settings/sync": ["../cloud-documents/CloudSyncSettingsPage.tsx"],
  "/settings/notifications": ["../../routes/NotificationSettingsPage.tsx"],
  "/settings/about": ["../../routes/AboutSettingsPage.tsx"],
  "/settings/developer": ["../../routes/DeveloperSettingsPage.tsx"],
  "/settings/ai/general": ["AiGeneralSettingsPage.tsx", "MemorySettings.tsx", "project-terminal-preference.ts"],
  "/settings/ai/agent": ["AiAgentSettingsPage.tsx", "AgentParameterEditor.tsx", "AgentModelSelector.tsx", "ModelFilters.tsx"],
  "/settings/ai/usage": ["../ai-usage/AiUsageAnalyticsPage.tsx", "../ai-usage/UsageLogTable.tsx", "../ai-usage/UsageLogDetailModal.tsx"],
  "/settings/ai/providers": ["AiProvidersPage.tsx", "RemoteModelDialog.tsx", "provider-form.ts"],
  "/settings/ai/models": ["AiModelsPage.tsx", "RemoteModelDialog.tsx", "ModelFilters.tsx", "model-config.ts", "provider-form.ts"],
  "/settings/ai/plugins": ["McpPluginsPage.tsx", "McpInstallDialog.tsx", "McpConfigFields.tsx", "mcp-manual-install.ts"],
  "/settings/ai/plugins?tab=skills": ["InstalledSkillsPanel.tsx"],
  "/settings/ai/mcp-market": ["McpMarketPage.tsx", "mcp-market-config.ts"],
  "/settings/ai/web-search": ["WebSearchSettingsPage.tsx", "web-search-form.ts"],
  "/settings/ai/translation": ["TranslationSettingsPage.tsx", "translation-form.ts"],
  "/settings/ai/vector-databases": ["VectorDatabaseSettingsPage.tsx", "vector-database-form.ts"],
  "/settings/ai/parser-engines": ["ParserEngineSettingsPage.tsx"],
};

const optionTargets = new Map([
  ["themeOptions", "界面主题"],
  ["navigationLayoutOptions", "功能区布局"],
  ["projectTerminalOptions", "项目终端"],
  ["environmentPresets", "任务环境变量"],
]);
const textProps = new Set([
  "title", "label", "description", "detail", "hint", "placeholder", "aria-label", "ariaLabel",
  "editLabel", "idleLabel", "confirmLabel", "cancelLabel", "choices",
]);

// Only follow display expressions. Never evaluate page modules, callbacks, conditions or field values.
function extractCopy(file: string, source: string) {
  const { program, errors } = parseSync(file, source);
  if (errors.length) throw new Error(file + ": " + errors[0].message);
  const entries = new Map<string, string>();
  let anchor = "";
  const parents: string[] = [];
  const add = (value: string, target = anchor) => {
    const text = value.replace(/\s+/g, " ").trim();
    if (/\p{L}/u.test(text) && !entries.has(text)) entries.set(text, target);
  };

  function display(node: ESTree.Node | null | undefined) {
    switch (node?.type) {
      case "Literal": if (typeof node.value === "string") add(node.value); break;
      case "TemplateLiteral": for (const part of node.quasis) add(part.value.raw); break;
      case "JSXExpressionContainer": display(node.expression); break;
      case "ConditionalExpression": display(node.consequent); display(node.alternate); break;
      case "LogicalExpression": display(node.right); break;
      case "BinaryExpression": if (node.operator === "+") { display(node.left); display(node.right); } break;
      case "TSAsExpression": display(node.expression); break;
      case "ArrayExpression": node.elements.forEach(display); break;
      case "ObjectExpression":
        for (const prop of node.properties) if (prop.type === "Property") display(prop.value);
        break;
    }
  }

  // The appearance pane shares a module with the navigation itself.
  if (file.endsWith("/SettingsPage.tsx")) {
    program.body = program.body.filter(node =>
      node.type === "ExportNamedDeclaration" && node.declaration?.type === "FunctionDeclaration"
        ? node.declaration.id?.name === "AppearanceSettingsPage"
        : node.type === "VariableDeclaration" && node.declarations.some(d =>
          d.id.type === "Identifier" && ["themeOptions", "navigationLayoutOptions"].includes(d.id.name)));
  }
  new Visitor({
    JSXElement(node) {
      parents.push(anchor);
      for (const child of node.children) {
        if (child.type === "JSXExpressionContainer") display(child);
      }
      const { name, attributes } = node.openingElement;
      if (name.type !== "JSXIdentifier" || !["SettingsRow", "SettingsNumberRow", "SettingsEntry"].includes(name.name)) return;
      for (const attr of attributes) {
        if (attr.type === "JSXAttribute" && ["title", "name"].includes(String(attr.name.name))
            && attr.value?.type === "Literal" && typeof attr.value.value === "string") {
          anchor = attr.value.value;
          add(anchor);
        }
      }
    },
    "JSXElement:exit"() { anchor = parents.pop() ?? ""; },
    JSXText(node) { add(node.value); },
    JSXAttribute(node) { if (textProps.has(String(node.name.name))) display(node.value); },
    Property(node) {
      if (node.key.type !== "Identifier") return;
      if (textProps.has(node.key.name) || (anchor === "任务环境变量" && node.key.name === "key")) {
        display(node.value);
      }
    },
    VariableDeclarator(node) {
      if (node.id.type !== "Identifier") return;
      const name = node.id.name;
      const optionTarget = optionTargets.get(name);
      if (optionTarget) {
        parents.push(anchor);
        anchor = optionTarget;
      }
      if (/Labels$/.test(name) || [
        "sourceName", "stateName", "remoteAuth", "manualNpmKind", "manifestKind", "registryKind",
        "markItDownFormats", "label",
      ].includes(name)) display(node.init);
      if (name === "tiers" && node.init?.type === "TSAsExpression" && node.init.expression.type === "ArrayExpression") {
        for (const tier of node.init.expression.elements) {
          if (tier?.type !== "ArrayExpression") continue;
          const [, title, hint] = tier.elements;
          if (title?.type === "Literal" && typeof title.value === "string") {
            add(title.value);
            if (hint?.type === "Literal" && typeof hint.value === "string") add(hint.value, title.value);
          }
        }
      }
    },
    "VariableDeclarator:exit"(node) {
      if (node.id.type === "Identifier" && optionTargets.has(node.id.name)) anchor = parents.pop() ?? "";
    },
    ReturnStatement(node) {
      if (file.endsWith("/translation-form.ts") || file.endsWith("/InstalledSkillsPanel.tsx")) {
        if (node.argument?.type === "Literal" && typeof node.argument.value === "string"
            && /\p{Script=Han}/u.test(node.argument.value)) add(node.argument.value);
      }
    },
    CallExpression(node) {
      if (node.callee.type === "Identifier" && node.callee.name === "field") {
        display(node.arguments[1]);
        display(node.arguments[3]);
      }
    },
  }).visit(program);
  return entries;
}

export function settingsSearchIndex(): Plugin {
  let root: string;
  return {
    name: "settings-search-index",
    configResolved(config) { root = config.root; },
    resolveId(id) { if (id === moduleName) return "\0" + id; },
    load(id) {
      if (id !== "\0" + moduleName) return;
      const read = (path: string) => {
        this.addWatchFile(path);
        return readFileSync(path, "utf8");
      };
      const index: Record<string, [string, string][]> = {};
      for (const [route, files] of Object.entries(sources)) {
        const entries = new Map<string, string>();
        for (const file of files) {
          const path = resolve(root, "src/features/ai-settings", file);
          for (const [text, target] of extractCopy(path.replaceAll("\\", "/"), read(path))) {
            if (!entries.has(text)) entries.set(text, target);
          }
        }
        index[route] = [...entries];
      }
      const catalog: Record<string, { title: string; group: string; description: string }> =
        JSON.parse(read(resolve(root, "agent-runtime/src/runtime-parameters.json")));
      for (const [key, spec] of Object.entries(catalog)) {
        index["/settings/ai/agent"].push([key + " · " + spec.title + " · " + spec.group + " · " + spec.description, "Agent 运行参数"]);
      }
      return "export default " + JSON.stringify(index);
    },
  };
}
