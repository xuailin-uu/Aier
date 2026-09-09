import { readFileSync } from "node:fs";

import { describe, expect, it } from "vitest";

const read = (relative: string) =>
  readFileSync(new URL(relative, import.meta.url), "utf8");

const app = read("../../app/App.tsx");
const settings = read("../../routes/SettingsPage.tsx");
const market = read("./McpMarketPage.tsx");
const installDialog = read("./McpInstallDialog.tsx");
const plugins = read("./McpPluginsPage.tsx");
const configFields = read("./McpConfigFields.tsx");
const styles = read("./mcp-plugins.css");

describe("MCP 插件安装与管理入口", () => {
  it("在 MCP 市场之后提供独立的懒加载插件路由", () => {
    const marketIndex = settings.indexOf('label: "MCP 市场"');
    const pluginsIndex = settings.indexOf('label: "插件"');
    expect(marketIndex).toBeGreaterThan(-1);
    expect(pluginsIndex).toBeGreaterThan(marketIndex);
    expect(settings).toContain('path: "/settings/ai/plugins"');
    expect(app).toContain("const McpPluginsPage = lazy");
    expect(app).toContain('path="ai/plugins"');
  });

  it("市场安装完成后进入插件页，已安装服务直接进入管理", () => {
    expect(market).toContain("<McpInstallDialog");
    expect(market).toContain("installedByMarketIdentifier.get");
    expect(market).toContain('navigate(`/settings/ai/plugins?plugin=');
    expect(installDialog).toContain("commands.prepareMcpPluginInstall");
    expect(installDialog).toContain("commands.installMcpPlugin");
    expect(installDialog).toContain("commands.authorizeMcpPlugin");
  });

  it("管理页覆盖查看、编辑、测试、启停和确认卸载且不接入 Agent", () => {
    for (const command of [
      "commands.getMcpPlugin",
      "commands.updateMcpPlugin",
      "commands.testMcpPluginConnection",
      "commands.setMcpPluginEnabled",
      "commands.previewUninstallMcpPlugin",
      "commands.uninstallMcpPlugin",
    ]) {
      expect(plugins).toContain(command);
    }
    expect(plugins).not.toContain("startAiChatGeneration");
    expect(plugins).not.toContain("controlAiAgentTask");
    expect(configFields).toContain('kind: field.pathKind ?? "directory"');
    expect(configFields).toContain("ownerId,");
    expect(configFields).toContain('readOnly={field.kind === "path"}');
  });

  it("沿用设置页语义令牌和统一弹窗按钮", () => {
    expect(styles).not.toMatch(/#[0-9a-f]{3,8}/i);
    expect(styles).not.toContain("--font-size-");
    expect(styles).not.toContain("--font-weight-");
    expect(installDialog).toContain("settings-action--primary");
    expect(installDialog).toContain("settings-action--quiet");
    expect(plugins).toContain("settings-action--edit");
    expect(plugins).toContain("settings-action--delete");
    expect(plugins).toContain("showSaveSuccessToast");
  });
});
