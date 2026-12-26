import { readFileSync } from "node:fs";
import { resolve } from "node:path";
import { parseSync, Visitor, type Plugin } from "vite";

// Keep LobeHub's ordered match rules without eagerly importing every icon component.
export function lobeModelIndex(): Plugin {
  const moduleName = "virtual:lobe-model-index";
  let path: string;
  return {
    name: "lobe-model-index",
    configResolved(config) { path = resolve(config.root, "node_modules/@lobehub/icons/es/features/modelConfig.js"); },
    resolveId(id) { if (id === moduleName) return "\0" + id; },
    load(id) {
      if (id !== "\0" + moduleName) return;
      this.addWatchFile(path);
      const { program, errors } = parseSync(path, readFileSync(path, "utf8"));
      if (errors.length) throw new Error(errors[0].message);
      const rules: Array<[string, string[]]> = [];
      new Visitor({
        VariableDeclarator(node) {
          if (node.id.type !== "Identifier" || node.id.name !== "modelMappings" || node.init?.type !== "ArrayExpression") return;
          for (const item of node.init.elements) {
            if (item?.type !== "ObjectExpression") throw new Error("Invalid LobeHub model mapping");
            let icon = "";
            const keywords: string[] = [];
            for (const prop of item.properties) {
              if (prop.type !== "Property" || prop.key.type !== "Identifier") continue;
              if (prop.key.name === "Icon" && prop.value.type === "Identifier") icon = prop.value.name;
              if (prop.key.name === "keywords" && prop.value.type === "ArrayExpression") {
                for (const word of prop.value.elements) {
                  if (word?.type !== "Literal" || typeof word.value !== "string") throw new Error("Invalid LobeHub keyword");
                  keywords.push(word.value);
                }
              }
            }
            if (!icon || !keywords.length) throw new Error("Incomplete LobeHub model mapping");
            rules.push([icon, keywords]);
          }
        },
      }).visit(program);
      if (!rules.length) throw new Error("No LobeHub model mappings found");
      return "export default " + JSON.stringify(rules);
    },
  };
}
