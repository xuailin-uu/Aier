// Local URLs keep code fences offline and avoid fetching model-provided names.
const icons = import.meta.glob<string>("./language-icons/*.svg", {
  eager: true, import: "default", query: "?url&no-inline",
});
const aliases = new Map(Object.entries({
  js: "javascript", mjs: "javascript", cjs: "javascript", ts: "typescript", mts: "typescript", cts: "typescript",
  jsx: "react", tsx: "react", py: "python", python3: "python", rb: "ruby", rs: "rust", golang: "go",
  cs: "csharp", "c#": "csharp", "c++": "cplusplus", cpp: "cplusplus", hpp: "cplusplus", h: "c", kt: "kotlin",
  sh: "bash", shell: "bash", zsh: "bash", console: "bash", shellscript: "bash", ps1: "powershell", pwsh: "powershell",
  html: "html5", htm: "html5", css: "css3", scss: "sass", svg: "xml", jsonc: "json", json5: "json",
  yml: "yaml", md: "markdown", mdx: "markdown", sql: "postgresql", postgres: "postgresql",
  dockerfile: "docker", diff: "git", patch: "git", tf: "terraform", gql: "graphql",
}));

export function languageIcon(language: string) {
  const slug = aliases.get(language) ?? language;
  return icons["./language-icons/" + slug + ".svg"];
}
