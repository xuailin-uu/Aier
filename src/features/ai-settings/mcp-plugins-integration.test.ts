import { readFileSync } from "node:fs";

import { describe, expect, it } from "vitest";

const read = (relative: string) =>
  readFileSync(new URL(relative, import.meta.url), "utf8");

const app = read("../../app/App.tsx");
const pages = read("./pages.ts");
const settings = read("../../routes/SettingsPage.tsx");
const market = read("./McpMarketPage.tsx");
const installPanel = read("./McpInstallDialog.tsx");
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
    expect(pages).toContain("const McpPluginsPage = lazy");
    expect(app).toContain('path="ai/plugins"');
  });

  it("市场安装完成后进入插件页，已安装服务直接进入管理", () => {
    expect(market).toContain("<McpInstallPanel");
    expect(market).toContain("installedByMarketIdentifier.get");
    expect(market).toContain('navigate(`/settings/ai/plugins?plugin=');
    expect(installPanel).toContain("commands.prepareMcpPluginInstall");
    expect(installPanel).toContain("commands.installMcpPlugin");
    expect(installPanel).toContain("commands.authorizeMcpPlugin");
  });

  it("管理页使用同一编辑窗口覆盖详情、配置、测试、启停和确认卸载", () => {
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
    expect(plugins).not.toContain("PluginEditDialog");
    expect(plugins).not.toContain("<Eye");
    expect(plugins).toContain('className="dialog-content mcp-market-detail mcp-plugin-editor"');
    expect(plugins).toContain('value="configuration"');
    expect(plugins).toContain("secretPreviews={detail.secretPreviews}");
    expect(configFields).toContain('kind: field.pathKind ?? "directory"');
    expect(configFields).toContain("ownerId,");
    expect(configFields).toContain('readOnly={field.kind === "path"}');
    expect(configFields).toContain("`${secretPreview}；输入新值可替换`");
  });

  it("沿用设置页语义令牌和统一弹窗按钮", () => {
    expect(styles).not.toMatch(/#[0-9a-f]{3,8}/i);
    expect(styles).not.toContain("--font-size-");
    expect(styles).not.toContain("--font-weight-");
    expect(installPanel).toContain("settings-action--primary");
    expect(installPanel).toContain("settings-action--quiet");
    expect(plugins).toContain("settings-action--edit");
    expect(plugins).toContain("settings-action--delete");
    expect(plugins).toContain("showSaveSuccessToast");
    expect(plugins).toContain("mcp-plugin-editor__last-test");
  });

  it("列表显示安装时间和操作表头", () => {
    expect(plugins).toContain('<th className="mcp-plugins__installed-at">安装时间</th>');
    expect(plugins).toContain('dateTime={plugin.installedAt}');
    expect(plugins).toContain('<th className="settings-table__actions-column">操作</th>');
    expect(plugins).toContain('<td className="settings-table__actions-column">');
  });

  it("插件配置头部沿用市场详情的标签与链接样式", () => {
    expect(plugins).not.toContain("<Tag");
    expect(plugins).toContain('className="mcp-market-detail__version" title="已安装版本"');
    expect(plugins).toContain('className="mcp-market-detail__author"');
    expect(styles).not.toContain(".mcp-market-detail.mcp-plugin-editor .mcp-market-detail__version");
    expect(styles).not.toContain(".mcp-market-detail.mcp-plugin-editor .mcp-market-detail__author");
    expect(styles).toMatch(/\.mcp-plugin-editor__repository-link \{[^}]*width: 24px;[^}]*height: 24px;/s);
    expect(styles).toContain("outline-offset: var(--focus-ring-offset);");
  });
});
