import index from "virtual:settings-search-index";

function normalize(text: string) {
  return text.normalize("NFKC").toLowerCase().replace(/\s+/gu, "");
}

const pages = Object.fromEntries(Object.entries(index).map(([path, entries]) => [
  path, entries.map(([text, target]) => ({ text, target, key: normalize(text) })),
]));

export type SettingsMatch = {
  path: string;
  text: string;
  target: string;
  excerpt: string;
  priority: number;
};

const plugins = "/settings/ai/plugins";
const pluginDestinations = [
  { path: plugins, label: "MCP" },
  { path: plugins + "?tab=skills", label: "已安装的 Skills · 技能" },
  { path: "/settings/ai/mcp-market", label: "MCP 市场" },
];

// Keep short labels intact and avoid losing the matched word to CSS ellipsis.
function excerptFor(text: string, position: number) {
  if (position <= 6) return text;
  let offset = 0;
  let length = 0;
  for (const char of text) {
    if (length >= position) break;
    length += normalize(char).length;
    offset += char.length;
  }
  const before = text.slice(0, offset);
  const boundary = before.search(/[，。、：·；]\s*[^，。、：·；]{0,5}$/u);
  if (boundary >= 0) return text.slice(boundary + 1).trimStart();
  return "…" + Array.from(before).slice(-2).join("") + text.slice(offset);
}

// Keep one destination per menu item. A phrase in one field outranks scattered
// words. A match in a short title outranks the same words in longer help text.
export function matchSettingsPage(group: string, label: string, path: string, query: string): SettingsMatch | null {
  const terms = query.trim().normalize("NFKC").toLowerCase().split(/\s+/u);
  const heading = normalize(group + label);
  const base = { path, text: "", target: "", excerpt: "", priority: 6 };
  if (heading.includes(terms.join(""))) return base;

  const remaining = terms.filter(term => !heading.includes(term));
  if (!remaining.length) return base;
  const destinations = path === plugins ? pluginDestinations : [{ path, label: "" }];
  let result: SettingsMatch | null = null;
  for (const destination of destinations) {
    const entries = pages[destination.path] ?? [];
    const name = normalize(destination.label);
    const words = remaining.filter(term => !name.includes(term));
    if (!words.length) {
      return { ...base, path: destination.path, text: destination.label, excerpt: destination.label, priority: 5 };
    }
    if (!words.every(word => entries.some(entry => entry.key.includes(word)))) continue;
    const phrase = words.join("");
    for (const entry of entries) {
      const matches = words.filter(word => entry.key.includes(word));
      if (!matches.length) continue;
      const priority = entry.key === phrase ? 4
        : (entry.key.includes(phrase) ? 2 : 0) + matches.length / words.length + 1 / entry.key.length;
      if (result && priority <= result.priority) continue;
      const start = entry.key.indexOf(matches[0]!);
      result = {
        path: destination.path,
        target: entry.target || entry.text,
        text: entry.text,
        excerpt: excerptFor(entry.text, start),
        priority,
      };
    }
  }
  return result;
}

// Settings are lazy and some rows appear only after their own data arrives.
// Do not open editors, move focus or invoke controls while locating a match.
export function locateSetting(content: HTMLElement, target: string) {
  const observer = new MutationObserver(locate);
  const timeout = window.setTimeout(stop, 3000);
  function stop() {
    observer.disconnect();
    window.clearTimeout(timeout);
  }
  function locate() {
    const labels = content.querySelectorAll<HTMLElement>(
      ".settings-row strong, .settings-entry__title strong, .settings-entry__copy > span, h2, h3, p, button",
    );
    for (const label of labels) {
      if (label.textContent?.trim() !== target && label.getAttribute("aria-label") !== target) continue;
      stop();
      (label.closest(".settings-row, .settings-entry") ?? label).scrollIntoView({ block: "center" });
      return;
    }
  }
  observer.observe(content, { childList: true, subtree: true });
  locate();
  return stop;
}
