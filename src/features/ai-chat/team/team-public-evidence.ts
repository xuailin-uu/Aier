import { stripUserSkillPrefix } from "../../../lib/agent/skill-display";

const hidden = "【已隐藏】";
const privateKey = /-----BEGIN ([A-Z0-9 ]*PRIVATE KEY)-----[\s\S]*?(?:-----END \1-----|$)/g;
const fieldPattern = [
  "(?:proxy[-_]?)?authorization", "(?:set[-_]?)?cookie", "(?:x[-_]?)?api[-_]?key",
  "(?:(?:access|refresh|id|api|auth|session)[-_]?)?token", "password", "(?:client[-_]?)?secret",
  "private[-_]?key", "reasoning[-_]?content", "raw[-_]?reasoning", "chain[-_]?of[-_]?thought",
].join("|");
const privateField = new RegExp("^(?:" + fieldPattern + ")$", "i");
const pair = new RegExp(
  String.raw`((?:--(?:${fieldPattern})[ \t]+|(?:^|[^a-z0-9])(?:${fieldPattern})["']?[ \t]*[:=][ \t]*))` +
  String.raw`("(?:[^"\\]|\\.)*"?|'[^']*'?|[^\s,;}&]+)`, "gi",
);

function sensitive(key: unknown) {
  return typeof key === "string" && (privateField.test(key.replace(/[-_\s]/g, "")) ||
    /_(?:api_key|access_token|auth_token|private_key|client_secret|token|password|secret)$/i.test(key));
}

function redactText(value: string) {
  return stripUserSkillPrefix(value)
    .replace(privateKey, hidden)
    .replace(/(^|[\r\n])([ \t]*(?:(?:proxy-)?authorization|(?:set-)?cookie):[ \t]*)[^\r\n]*/gi, "$1$2" + hidden)
    .replace(/\b(Bearer|Authorization:\s*Basic)\s+[\w.~+/=-]+/gi, "$1 " + hidden)
    .replace(pair, "$1" + hidden);
}

export function publicText(value: string): string {
  return /^\s*[\[{]/.test(value) ? publicEvidence(value).text : redactText(value);
}

export function publicEvidence(value: string): { text: string; tree: object | null } {
  const source = stripUserSkillPrefix(value);
  let modified = false;
  try {
    const parsed: unknown = JSON.parse(source, function (this: Record<string, unknown>, key, field: unknown) {
      const paired = key === "value" && sensitive(this.name ?? this.key);
      const flag = Array.isArray(this) && this[Number(key) - 1];
      const argument = typeof flag === "string" && flag.startsWith("--") && sensitive(flag);
      const next = paired || argument || sensitive(key) ? hidden : typeof field === "string" ? publicText(field) : field;
      if (next !== field) modified = true;
      return next;
    });
    return { text: modified ? JSON.stringify(parsed, null, 2) : source, tree: typeof parsed === "object" && parsed !== null ? parsed : null };
  } catch {
    return { text: redactText(source), tree: null };
  }
}
