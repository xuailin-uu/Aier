import { createElement } from "react";
import { renderToStaticMarkup } from "react-dom/server";
import { describe, expect, it } from "vitest";

import type { AiModel } from "../../lib/ipc/bindings";
import { AgentModelSelector } from "../ai-settings/chat";
import { newModelDefaults } from "../ai-settings/model-config";

const model: AiModel = {
  ...newModelDefaults(),
  id: "config-a", providerId: "provider-a", providerName: "供应商 A", providerIcon: null,
  purpose: "chat", modelId: "my-model", displayName: "对话一", isDefault: false,
  icon: { source: "svg", value: "<svg />" }, sortOrder: 0, createdAt: "", updatedAt: "",
};

function render(options: Partial<Parameters<typeof AgentModelSelector>[0]>) {
  return renderToStaticMarkup(createElement(AgentModelSelector, {
    title: "对话模型", models: [model], value: model.id, open: false, disabled: false,
    onOpenChange() {}, onSelect() {}, ...options,
  }));
}

describe("全局模型选择", () => {
  it("对话入口仅显示模型名和已保存的图标，保留长名称截断和按键提示", () => {
    const html = render({ composer: true, allowInherit: false, triggerTitle: "选择下一条消息的模型" });
    expect(html).toContain('class="ai-chat-model__name">对话一');
    expect(html).toContain("data:image/svg+xml");
    expect(html).toContain('title="选择下一条消息的模型"');
    expect(html).not.toContain("供应商 A");
  });

  it("配置入口显示所属供应商，禁用时不可点击", () => {
    const html = render({ disabled: true });
    expect(html).toContain("对话一 · 供应商 A");
    expect(html).toContain('disabled=""');
  });

  it("区分协作继承、知识库留空及失效配置", () => {
    expect(render({ value: null })).toContain("沿用主模型");
    expect(render({ value: null, clearLabel: "不使用重排序模型" })).toContain("不使用重排序模型");
    expect(render({ value: "deleted", clearLabel: "暂不选择" })).toContain("已失效的配置");
    expect(render({ value: null, allowInherit: false })).not.toContain("沿用主模型");
  });
});
