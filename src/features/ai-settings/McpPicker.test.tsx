import type { ReactNode } from "react";
import { renderToStaticMarkup } from "react-dom/server";
import { beforeEach, describe, expect, it, vi } from "vitest";
import type { McpPluginSummary } from "../../lib/ipc/bindings";

const mocks = vi.hoisted(() => ({ query: vi.fn(), list: vi.fn() }));
vi.mock("@tanstack/react-query", () => ({ useQuery: mocks.query }));
vi.mock("@tanstack/react-virtual", () => ({
  useVirtualizer: ({ count }: { count: number }) => ({
    getTotalSize: () => count * 72,
    getVirtualItems: () => Array.from({ length: count }, (_, index) => ({ index, size: 72, start: index * 72 })),
    scrollToOffset: vi.fn(), scrollToIndex: vi.fn(),
  }),
}));
vi.mock("../../lib/ipc/bindings", () => ({ commands: { listMcpPlugins: mocks.list } }));
vi.mock("./ipc", () => ({ commandData: (value: unknown) => value, errorMessage: () => "加载失败" }));
vi.mock("../../components/ui", () => {
  const Container = ({ children }: { children?: ReactNode }) => <div>{children}</div>;
  return {
    ElementButton: ({ children, disabled }: { children?: ReactNode; disabled?: boolean }) => <button disabled={disabled}>{children}</button>,
    Select: Container, SelectContent: Container, SelectItem: Container,
    SelectTrigger: Container, SelectValue: Container,
  };
});

import { McpPicker } from "./McpPicker";

function plugin(id: string, enabled = true): McpPluginSummary {
  return { id, enabled, name: id, canonicalName: id, description: "服务说明", marketIdentifier: id,
    icon: null, source: "curated", version: "1.0.0", installKind: "remote", transport: "streamableHttp",
    testStatus: "healthy", lastTestedAt: null, lastLatencyMs: null, toolCount: 1,
    promptCount: 0, resourceCount: 0, resourceTemplateCount: 0,
    installedAt: "", updatedAt: "" };
}

beforeEach(() => {
  mocks.query.mockReset();
  mocks.list.mockReset();
  mocks.query.mockReturnValue({ data: [plugin("服务甲"), plugin("服务乙"), plugin("服务丙"), plugin("停用服务", false)], isPending: false, isError: false });
});

function renderPicker() {
  return renderToStaticMarkup(<McpPicker listId="picker" selectedIds={["服务甲", "服务乙"]}
    disabled={false} onSelectionChange={vi.fn()} />);
}

describe("聊天 MCP 面板", () => {
  it("只显示已启用服务，第三个服务仍可选，面板没有服务启停控件", () => {
    const html = renderPicker();
    expect(html).toContain("选择 服务丙");
    expect(html).not.toContain("停用服务");
    expect(html).not.toContain('role="switch"');
    expect(html).not.toContain("mcp-picker__enabled");
    expect(html).not.toContain("最多选择");
    expect(html).toContain("搜索已启用的 MCP 服务");
    expect(html).not.toContain("已选 2 个服务");
    expect(html).not.toContain("<footer");
    expect(html).not.toContain("清空");
    expect(html).not.toContain("完成");
    expect(html).toContain("search-field model-pool-search mcp-picker__search");
    expect(html).toContain('aria-label="工具 / Skill：1"');
    expect(html).not.toContain("仅显示已启用服务；选择会自动保存并供所有会话共用。");
    expect(html).toContain("lucide-hammer");
    expect(html).toContain("lucide-cloud");
    expect(html).toContain("mcp-picker__name-row");
    expect(html).toContain('data-location="remote"');
  });

  it("能力胶囊展示全部非零数量，与名称同行且不重复计算 Skill", () => {
    mocks.query.mockReturnValue({ data: [{ ...plugin("多能力服务"), toolCount: 2,
      promptCount: 3, resourceCount: 4, resourceTemplateCount: 5 }], isPending: false, isError: false });
    const html = renderPicker();
    for (const label of ["工具 / Skill：2", "提示词：3", "上下文资源：4", "资源模板：5"]) {
      expect(html).toContain(`aria-label="${label}"`);
    }
    for (const icon of ["hammer", "message-square-quote", "files", "layout-template"]) {
      expect(html).toContain(`lucide-${icon}`);
    }
    expect(html.match(/class="mcp-picker__capability"/g)).toHaveLength(4);
    const nameRow = html.slice(html.indexOf('class="mcp-picker__name-row"')).split("</div>")[0];
    expect(nameRow).toContain('aria-label="资源模板：5"');
    expect(nameRow).toContain('data-location="remote"');
  });

  it("不为服务不存在的能力显示零数量胶囊", () => {
    const html = renderPicker();
    expect(html).not.toContain('aria-label="提示词：0"');
    expect(html).not.toContain('aria-label="上下文资源：0"');
    expect(html).not.toContain('aria-label="资源模板：0"');
  });

  it("本地服务使用市场同款笔记本图标与本地标识", () => {
    mocks.query.mockReturnValue({ data: [{ ...plugin("本地服务"), installKind: "npm", transport: "stdio" }], isPending: false, isError: false });
    const html = renderPicker();
    expect(html).toContain("lucide-laptop");
    expect(html).toContain('data-location="local"');
  });

  it("查询只读的已启用服务列表", async () => {
    renderPicker();
    mocks.list.mockResolvedValue({ items: [], currentPage: 1, totalPages: 1 });
    const options = mocks.query.mock.calls[0]?.[0] as {
      queryFn: (context: { signal: AbortSignal }) => Promise<unknown>;
    };
    await options.queryFn({ signal: new AbortController().signal });
    expect(mocks.list).toHaveBeenCalledExactlyOnceWith({ query: null, filter: "enabled", page: 1, pageSize: 50 });
  });
});
