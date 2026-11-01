import type { DataNode } from "antd/es/tree";

export function jsonTreeNodes(value: unknown): DataNode[] {
  let count = 0;
  const labelText = (label: string) => label.length > 160 ? `${label.slice(0, 160)}…` : label;
  function node(value: unknown, label: string, path: string, depth: number): DataNode {
    count++;
    label = labelText(label);
    if (value !== null && typeof value === "object") {
      if (depth >= 24 || count >= 1500) return { key: path, title: `${label}: …（请使用 JSON 视图）` };
      const entries = Object.entries(value);
      const children: DataNode[] = [];
      for (const [key, child] of entries) { if (count >= 1499) { if (count < 1500) { count++; children.push({ key: `${path}/limit`, title: "更多内容请使用 JSON 视图" }); } break; } children.push(node(child, key, `node-${count}`, depth + 1)); }
      return { key: path, title: `${label} ${Array.isArray(value) ? `[${entries.length}]` : `{${entries.length}}`}`, children };
    }
    return { key: path, title: `${label}: ${JSON.stringify(typeof value === "string" && value.length > 256 ? `${value.slice(0, 256)}…` : value)}` };
  }
  return [node(value, "root", "root", 0)];
}
