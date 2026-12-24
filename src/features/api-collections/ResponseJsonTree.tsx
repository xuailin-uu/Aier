import JsonView from "@uiw/react-json-view";
import { ChevronDown } from "lucide-react";
import { useMemo } from "react";

// Keep original array indexes and ancestor paths when filtering nested values.
export function matchingTree(value: object, query: string): object | undefined {
  if (!query) return value;
  const matches: [string, unknown][] = [];
  for (const [key, child] of Object.entries(value as Record<string, unknown>)) {
    if (key.toLowerCase().includes(query)) matches.push([key, child]);
    else if (typeof child === "object" && child !== null) {
      const nested = matchingTree(child, query);
      if (nested) matches.push([key, nested]);
    } else if (String(child).toLowerCase().includes(query)) matches.push([key, child]);
  }
  if (!matches.length) return undefined;
  const result = Object.fromEntries(matches);
  return Array.isArray(value) ? Object.assign([], result) : result;
}

export default function ResponseJsonTree({ value, search }: { value: object; search: string }) {
  const tree = useMemo(() => matchingTree(value, search.toLowerCase()), [value, search]);
  if (!tree) return <div className="empty-panel capture-empty">没有匹配的数据</div>;
  return <div className="capture-json-tree collection-response-tree">
    <JsonView key={search} value={tree} collapsed={search ? false : 1}
      style={{ fontSize: "var(--api-ui-font-size)" }}
      displayDataTypes={false} displayObjectSize={false} enableClipboard={false}
      shortenTextAfterLength={0} highlightUpdates={false}>
      <JsonView.Arrow render={({ style }, { keyName }) =>
        <button type="button" style={style} aria-label={String(keyName ?? "根节点")}
          aria-expanded={style?.transform === "rotate(0deg)"}>
          <ChevronDown size={14} />
        </button>
      } />
    </JsonView>
  </div>;
}
