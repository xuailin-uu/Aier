import { readFileSync } from "node:fs";

import { describe, expect, it } from "vitest";

const pageSource = readFileSync(new URL("./EnvironmentVariablesPage.tsx", import.meta.url), "utf8");
const tableSource = readFileSync(new URL("./EnvironmentVariablesTable.tsx", import.meta.url), "utf8");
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
    expect(pageSource).toContain("PATH 管理");
    expect(stylesSource).toMatch(
      /\.environment-variables-toolbar\s*\{[\s\S]*?display:\s*grid;/,
    );
  });

  it("shows the current view as a heading and switches from the action row without losing PATH drafts", () => {
    const pathSource = readFileSync(new URL("./EnvironmentPathManager.tsx", import.meta.url), "utf8");
    expect(pageSource).toContain('showPath ? "PATH 管理" : "环境变量"');
    expect(pageSource).not.toContain("Tabs.Trigger");
    expect(pageSource).toMatch(/环境变量来源[\s\S]*?environment-toolbar-actions[\s\S]*?environment-switch[\s\S]*?刷新环境变量/);
    expect(pageSource).toContain("hidden={!showPath}");
    expect(pathSource).toContain("disabled={busy} onClick={onBack}>环境变量");
  });

  it("keeps the variable column label-free and moves row actions into shared menus", () => {
    expect(tableSource).not.toContain('className="environment-source-badge"');
    expect(tableSource).toContain('aria-label={`${row.name} 的更多操作`}');
    expect(tableSource).toContain('<ContextMenuTrigger asChild>');
    expect(tableSource).toContain('<DropdownMenuTrigger asChild>');
    expect(tableSource).not.toContain('className="environment-action');
    expect(tableSource).toContain('<VariableMenuItems kind="context" {...menuProps} />');
    expect(tableSource).toContain('<VariableMenuItems kind="dropdown" {...menuProps} />');
  });
});
