import { readFileSync } from "node:fs";
import { describe, expect, it } from "vitest";
import index from "virtual:settings-search-index";
import catalog from "../../agent-runtime/src/runtime-parameters.json";
import { matchSettingsPage } from "./settings-search";

describe("设置页全文搜索", () => {
  it("每个导航入口都有自己的页面文案", () => {
    const source = readFileSync(new URL("./SettingsPage.tsx", import.meta.url), "utf8");
    const paths = Array.from(source.matchAll(/path: "(\/settings\/[^"]+)"/g), match => match[1]!);
    expect(paths.length).toBeGreaterThan(0);
    for (const path of paths) expect(index[path]?.length, path).toBeGreaterThan(0);
  });

  it.each([
    ["/settings/appearance", "适合弱光环境"],
    ["/settings/appearance", "使用标签页"],
    ["/settings/notifications", "知识库文档处理"],
    ["/settings/about", "检查更新"],
    ["/settings/sync", "坚果云第三方应用密码"],
    ["/settings/ai/general", "剩余空间"],
    ["/settings/ai/general", "默认应用"],
    ["/settings/ai/general", "Ctrl+Enter"],
    ["/settings/ai/general", "file explorer"],
    ["/settings/ai/general", "ＰｏｗｅｒＳｈｅｌｌ"],
    ["/settings/ai/general", "长期记忆"],
    ["/settings/ai/agent", "根因分析"],
    ["/settings/ai/agent", "agent.md"],
    ["/settings/ai/agent", "按模型类型筛选"],
    ["/settings/ai/usage", "调用记录"],
    ["/settings/ai/usage", "首字延迟"],
    ["/settings/ai/providers", "anthropic messages"],
    ["/settings/ai/models", "extra_body"],
    ["/settings/ai/models", "支持的维度列表"],
    ["/settings/ai/plugins", "浏览器授权"],
    ["/settings/ai/plugins", "Streamable HTTP"],
    ["/settings/ai/web-search", "语义搜索"],
    ["/settings/ai/web-search", "Firecrawl"],
    ["/settings/ai/translation", "备用服务"],
    ["/settings/ai/translation", "有道翻译"],
    ["/settings/ai/vector-databases", "Qdrant"],
    ["/settings/ai/vector-databases", "副本数"],
    ["/settings/ai/parser-engines", "OCR"],
    ["/settings/ai/parser-engines", "复杂表格"],
  ])("无需挂载 %s 即可搜索 %s", (path, query) => {
    const match = matchSettingsPage("", "", path, query);
    expect(match?.path).toBe(path);
    expect(match?.excerpt).toBeTruthy();
  });

  it("支持跨标题和描述的多个词，且定位到所属设置行", () => {
    const search = (query: string) => matchSettingsPage("AI", "通用", "/settings/ai/general", query);
    expect(search("  AI  通用  Tab  预测  ")?.target).toBe("显示预测消息");
    expect(search("蓝色下划线")?.target).toBe("打开回复中的文件");
    expect(search("File Explorer")?.target).toBe("打开回复中的文件");
    expect(search("Ctrl+Enter")?.target).toBe("发送消息");
    expect(search("WSL")?.target).toBe("项目终端");
    expect(matchSettingsPage("通用", "外观", "/settings/appearance", "弱光")?.target).toBe("界面主题");
    expect(matchSettingsPage("AI", "智能体配置", "/settings/ai/agent", "根因分析")?.target).toBe("高级模型");
    expect(matchSettingsPage("AI", "智能体配置", "/settings/ai/agent", "交互式界面 选项 表单")?.target)
      .toBe("自动使用交互式界面");
    expect(search("AI 预测 坚果云")).toBeNull();
    expect(search("   ")?.excerpt).toBe("");
  });

  it("索引完整的 Agent 参数表，提供可见入口", () => {
    for (const [key, spec] of Object.entries(catalog)) {
      const match = matchSettingsPage("AI", "智能体配置", "/settings/ai/agent", key.toLowerCase());
      expect(match?.target).toBe("Agent 运行参数");
      expect(match?.text).toContain(spec.title);
      expect(match?.text).toContain(spec.description);
    }
  });

  it("按命中内容区分插件、技能和市场", () => {
    const find = (query: string) => matchSettingsPage("AI", "插件", "/settings/ai/plugins", query)?.path;
    expect(find("插件")).toBe("/settings/ai/plugins");
    expect(find("MCP")).toBe("/settings/ai/plugins");
    const plugin = matchSettingsPage("AI", "插件", "/settings/ai/plugins", "MCP");
    const agent = matchSettingsPage("AI", "智能体配置", "/settings/ai/agent", "MCP");
    expect(plugin!.priority).toBeGreaterThan(agent!.priority);
    expect(find("技能")).toBe("/settings/ai/plugins?tab=skills");
    expect(find("skills")).toBe("/settings/ai/plugins?tab=skills");
    expect(find("复制引用")).toBe("/settings/ai/plugins?tab=skills");
    expect(find("MCP市场")).toBe("/settings/ai/mcp-market");
    expect(find("GitHub 星标")).toBe("/settings/ai/mcp-market");
  });

  it("排除导航自身、样式、内部标识和事件处理代码", () => {
    expect(matchSettingsPage("通用", "外观", "/settings/appearance", "模型池")).toBeNull();
    const serialized = JSON.stringify(index);
    expect(serialized).not.toMatch(/is-spinning|cloudPassword|settings-navigation|ai\.invalid_agent_settings|onValueChange|已复制 extra_body 配置/);
  });
});
