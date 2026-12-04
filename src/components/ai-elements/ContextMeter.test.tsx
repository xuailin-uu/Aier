import { renderToStaticMarkup } from "react-dom/server";
import { describe, expect, it } from "vitest";
import { ContextMeter } from "./ContextMeter";

describe("多彩上下文用量", () => {
  it("展示采集到的五类用量，生成回复只计入对话，压缩回执只计保留内容", () => {
    const breakdown = { system: 11, tools: 17, files: 23, chat: 29, memory: 31 };
    const data = { breakdown, inputTokens: 90, outputTokens: 7, usedTokens: 97, maxTokens: 1000 };
    const card = renderToStaticMarkup(<ContextMeter {...data} />);
    for (const label of ["System 系统提示，11", "Tools 工具定义，17", "Files 文件，23", "Chat 对话，36", "Memory 记忆，31", "剩余，882"]) {
      expect(card).toContain(label + " Tokens");
    }
    const retained = renderToStaticMarkup(<ContextMeter {...data} retained />);
    expect(retained).toContain("Chat 对话，29 Tokens");
    expect(retained).toContain("剩余，889 Tokens");
  });
  it("根据实际输入、输出和窗口余量生成分段", () => {
    const card = renderToStaticMarkup(<ContextMeter usedTokens={650} maxTokens={1000} inputTokens={600} outputTokens={50} />);
    expect(card).toContain("输入，600 Tokens");
    expect(card).toContain("输出，50 Tokens");
    expect(card).toContain("剩余，350 Tokens");
    expect(card).toContain("65%");
  });

  it("压缩回执只使用保留的上下文估算", () => {
    const card = renderToStaticMarkup(<ContextMeter retained usedTokens={200} maxTokens={1000} inputTokens={900} outputTokens={30} />);
    expect(card).toContain("压缩后估算，200 Tokens");
    expect(card).toContain("剩余，800 Tokens");
    expect(card).not.toContain("输入，");
    expect(card).not.toContain("输出，");
  });

  it("未知上限时保留已知分类，没有用量回执时显示空状态", () => {
    const partial = renderToStaticMarkup(<ContextMeter usedTokens={16} inputTokens={16} />);
    expect(partial).toContain("输入，16 Tokens");
    expect(partial).toContain("窗口上限未知");
    expect(partial).not.toContain("ctx-percent");
    const empty = renderToStaticMarkup(<ContextMeter usedTokens={null} maxTokens={1000} />);
    expect(empty).toContain("暂无用量数据");
    expect(empty).not.toContain("ctx-bar");
  });
});
