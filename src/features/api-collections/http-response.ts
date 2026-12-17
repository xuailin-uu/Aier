import type { CollectionHttpResponse } from "../../lib/ipc/bindings";

type BodyPreview = Pick<CollectionHttpResponse, "body" | "headers" | "encoding"> & {
  execution: Pick<CollectionHttpResponse["execution"], "truncated">;
};

export function responseBody(value: BodyPreview) {
  const { body, headers, encoding, execution } = value;
  if (encoding !== "text") return { fileName: "response.txt" };
  const type = headers.find(header => header.name.toLowerCase() === "content-type")
    ?.value.split(";")[0]?.trim().toLowerCase() ?? "";
  if (!execution.truncated) {
    try {
      const parsed: unknown = JSON.parse(body);
      // JsonView requires an object root, including for JSON scalar responses.
      const tree = typeof parsed === "object" && parsed !== null ? parsed : { root: parsed };
      return { fileName: "response.json", tree };
    } catch { /* Non-JSON responses still use their declared language. */ }
  }
  const extension = /[/+]json$/.test(type) || /^\s*[[{]/.test(body) ? "json"
    : type === "text/html" || /^\s*<!doctype html/i.test(body) ? "html"
    : /[/+]xml$/.test(type) || /^\s*</.test(body) ? "xml"
    : type === "text/css" ? "css" : type.endsWith("/javascript") ? "js" : "txt";
  return { fileName: "response." + extension };
}

// Only change whitespace in validated JSON. Re-serializing parsed data would
// round large IDs, reorder numeric keys and lose repeated fields.
export function formatResponseJson(body: string) {
  let indent = "";
  return body.replace(/"(?:[^"\\]|\\.)*"|\s+|\[\s*\]|\{\s*\}|[[\]{},:]/g, token => {
    switch (token) {
      case "{": case "[":
        indent += "  ";
        return token + "\n" + indent;
      case "}": case "]":
        indent = indent.slice(2);
        return "\n" + indent + token;
      case ",": return ",\n" + indent;
      case ":": return ": ";
      default: return token.startsWith('"') ? token : token.replace(/\s/g, "");
    }
  });
}

export function responseStatusGroup(status: number | null) {
  return status !== null && status >= 100 && status < 600 ? Math.floor(status / 100) : undefined;
}
