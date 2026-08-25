import { readFileSync } from "node:fs";

import { describe, expect, it } from "vitest";

const pageSource = readFileSync(new URL("./EnvironmentVariablesPage.tsx", import.meta.url), "utf8");
const stylesSource = readFileSync(new URL("./environment-variables.css", import.meta.url), "utf8");
const serviceSource = readFileSync(
  new URL("../../../src-tauri/src/modules/environment_variables/service.rs", import.meta.url),
  "utf8",
);

describe("environment variables page integration", () => {
  it("lists only Windows registry sources without enumerating WSL distributions", () => {
    expect(serviceSource).not.toContain("list_wsl_distributions");
    expect(pageSource).toContain("正在读取 Windows 环境变量");
    expect(pageSource).not.toContain("正在读取 Windows 与 WSL 环境变量");
  });

  it("places search and scope controls on a dedicated toolbar row", () => {
    expect(pageSource).toContain('className="environment-toolbar-filter-row"');
    expect(pageSource).toContain("用户变量");
    expect(pageSource).toContain("系统变量");
    expect(pageSource).toContain("Path 管理");
    expect(stylesSource).toMatch(
      /\.environment-variables-toolbar\s*\{[\s\S]*?display:\s*grid;/,
    );
  });

  it("keeps the variable column label-free and table actions icon-only", () => {
    expect(pageSource).not.toContain('className="environment-source-badge"');
    expect(pageSource).toContain('aria-label={`编辑 ${row.name}`}');
    expect(pageSource).toContain('aria-label={`删除 ${row.name}`}');
    expect(pageSource).not.toContain('<Pencil size={14} aria-hidden="true" />编辑');
    expect(pageSource).not.toContain('<Trash2 size={14} aria-hidden="true" />删除');
  });
});
