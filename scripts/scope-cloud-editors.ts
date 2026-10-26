import type { Plugin } from "postcss";

/** Native editor CSS must not reset the toolbox after a lazy import. */
export function scopeCloudEditorStyles(): Plugin {
  return {
    postcssPlugin: "cloud-document-editor-boundaries",
    Once(root) {
      const path = (root.source?.input.file ?? "").replaceAll("\\", "/");
      const board = path.includes("/@drawnix/drawnix/") && path.endsWith("/index.css");
      const sheet = /\/@univerjs\/preset-sheets-(?:core|sort|filter|conditional-formatting)\//.test(path) && path.endsWith("/index.css");
      if (!board && !sheet) return;
      // Univer portals carry its unique classes even when mounted outside the host.
      const scope = board ? ".cloud-editor--board" : ':where(.cloud-editor--sheet, [class^="univer-"], [class*=" univer-"])';
      root.walkRules(rule => {
        if (rule.parent?.type === "atrule" && rule.parent.name.endsWith("keyframes")) return;
        rule.selectors = rule.selectors.flatMap(selector => {
          if (selector === ":export") return [selector];
          if (sheet && /\.univer(?:-|\b)|\[data-univer/.test(selector)) return [selector];
          if ([":root", "html", "body"].includes(selector)) return [scope];
          return selector === "*" ? [scope, `${scope} *`] : [`${scope} ${selector}`];
        });
      });
    },
  };
}
