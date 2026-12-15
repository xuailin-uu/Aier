import { readFileSync } from "node:fs";

import { describe, expect, it } from "vitest";

const read = (relative: string) =>
  readFileSync(new URL(relative, import.meta.url), "utf8");

const app = read("../../app/App.tsx");
const pages = read("./pages.ts");
const settings = read("../../routes/SettingsPage.tsx");
const market = read("./McpMarketPage.tsx");
const marketStyles = read("./mcp-market.css");
const installPanel = read("./McpInstallDialog.tsx");
const plugins = read("./McpPluginsPage.tsx");
const configFields = read("./McpConfigFields.tsx");
const styles = read("./mcp-plugins.css");

describe("MCP 插件安装与管理入口", () => {
  it("侧栏只保留插件，市场从插件页进入并可返回", () => {
    expect(settings).not.toContain('label: "MCP 市场"');
    expect(settings).toContain('label: "插件"');
    expect(plugins).toContain("浏览 MCP 市场");
    expect(market).toContain("返回插件");
    expect(plugins).toContain('value="skills"');
    expect(plugins).toContain('value="mcp"');
    const skills = read("./InstalledSkillsPanel.tsx");
    expect(skills).toContain("commands.listAiSettingsSkills(groupId)");
    expect(skills).not.toContain("createAiChatConversation");
    expect(settings).toContain('path: "/settings/ai/plugins"');
    expect(pages).toContain("const McpPluginsPage = lazy");
    expect(app).toContain('path="ai/plugins"');
  });

  it("市场统计与日期共用网格行，单行描述仅从右端渐隐", () => {
    expect(marketStyles).toMatch(/__card-button > \.mcp-market__card-main \{[^}]*grid-template-rows: subgrid/);
    expect(marketStyles).toMatch(/__card-button > \.mcp-market__card-footer \{[^}]*grid-row: -3 \/ -1;[^}]*grid-template-rows: subgrid/);
    expect(marketStyles).toContain("mask-image: linear-gradient(to right, currentColor");
    expect(marketStyles).toContain("not scroll-state(scrollable: right)");
    expect(marketStyles).not.toContain("mask-image: linear-gradient(to bottom");
    expect(market).toContain('className="mcp-market__description" title={item.description}');
  });

  it("市场已安装徽章不受普通徽章的中性样式覆盖", () => {
    expect(marketStyles).toContain("background: var(--mcp-market-installed-background)");
    expect(marketStyles).toContain("color: var(--mcp-market-installed-foreground)");
    expect(marketStyles).toContain(".mcp-market__badges > span:not(.mcp-market__installed)");
    const tokens = read("../../styles/tokens.css");
    expect(tokens).toContain("--mcp-market-installed-background: var(--success)");
    expect(tokens).toContain("--mcp-market-installed-foreground: var(--success-foreground)");
  });

  it("市场安装完成后进入插件页，已安装服务直接进入管理", () => {
    expect(market).toContain("<McpInstallPanel");
    expect(market).toContain("installedByMarketIdentifier.get");
    expect(market).toContain('navigate(`/settings/ai/plugins?plugin=');
    expect(installPanel).toContain("commands.prepareMcpPluginInstall");
    expect(installPanel).toContain("commands.installMcpPlugin");
    expect(installPanel).not.toContain("commands.authorizeMcpPlugin");
    expect(plugins).toContain("commands.authorizeMcpPlugin");
    expect(plugins).toContain("new Channel<McpAuthorizationLink>");
    expect(plugins).toContain("复制登录链接");
    expect(plugins).toContain('openEditor(plugin.id, "configuration")');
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
    expect(configFields).toContain("preview={secretPreviews[field.id]}");
  });

  it("沿用设置页语义令牌和统一弹窗按钮", () => {
    expect(styles).not.toMatch(/#[0-9a-f]{3,8}/i);
    expect(styles).not.toContain("--font-size-");
    expect(styles).not.toContain("--font-weight-");
    expect(installPanel).toContain("settings-action--primary");
    expect(installPanel).toContain("settings-action--quiet");
    expect(plugins).toContain("<SettingsEntry");
    expect(plugins).toContain("settings-action--delete");
    expect(plugins).toContain("showSaveSuccessToast");
    expect(plugins).toContain("mcp-plugin-editor__last-test");
  });

  it("插件行显示安装时间，并提供配置、测试和卸载入口", () => {
    expect(plugins).toContain('dateTime={plugin.installedAt}');
    expect(plugins).toContain('onEdit={() => openEditor(plugin.id, "configuration")}');
    expect(plugins).toContain('run: () => void testPlugin(plugin)');
    expect(plugins).toContain('run: () => void previewUninstall(plugin)');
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
