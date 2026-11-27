import { describe, expect, it } from "vitest";

import {
  composerCommandQuery,
  matchingComposerCommands,
  securityReviewScope,
  webSearchCommandInput,
} from "./composer-commands";

describe("composer commands", () => {
  it("finds the installed MCP service picker from /mcp", () => {
    expect(composerCommandQuery("/MCP")).toBe("mcp");
    expect(matchingComposerCommands("mcp").map((command) => command.id)).toEqual(["mcp"]);
    expect(composerCommandQuery("/mcp question")).toBeNull();
  });
  it("opens only for a slash-prefixed command fragment", () => {
    expect(composerCommandQuery("/")).toBe("");
    expect(composerCommandQuery("/生")).toBe("生");
    expect(composerCommandQuery("普通消息")).toBeNull();
    expect(composerCommandQuery("/image prompt")).toBeNull();
  });

  it("matches commands by trigger, label, and future-facing keywords", () => {
    expect(matchingComposerCommands("image").map((command) => command.id)).toEqual([
      "imageGeneration",
    ]);
    expect(matchingComposerCommands("绘图").map((command) => command.id)).toEqual([
      "imageGeneration",
    ]);
    expect(matchingComposerCommands("missing")).toEqual([]);
  });

  it("allows reference images for image editing", () => {
    expect(matchingComposerCommands("image")[0]?.allowsAttachments).toBe(true);
  });

  it("matches the one-shot web search command", () => {
    expect(matchingComposerCommands("search").map((command) => command.id)).toEqual([
      "webSearch",
    ]);
    expect(matchingComposerCommands("联网").map((command) => command.id)).toEqual([
      "webSearch",
    ]);
  });

  it("matches the translation slash command in Chinese and English", () => {
    expect(matchingComposerCommands("翻译").map((command) => command.id)).toEqual([
      "translation",
    ]);
    expect(matchingComposerCommands("translate").map((command) => command.id)).toEqual([
      "translation",
    ]);
    expect(matchingComposerCommands("翻译")[0]?.allowsAttachments).toBe(false);
  });

  it("matches the prompt library command in Chinese and English", () => {
    expect(matchingComposerCommands("提示词").map((command) => command.id)).toEqual([
      "promptLibrary",
    ]);
    expect(matchingComposerCommands("prompt").map((command) => command.id)).toEqual([
      "promptLibrary",
    ]);
  });

  it("matches context compression in Chinese and English without attachments", () => {
    expect(matchingComposerCommands("压缩").map((command) => command.id)).toEqual([
      "contextCompression",
    ]);
    expect(matchingComposerCommands("compress").map((command) => command.id)).toEqual([
      "contextCompression",
    ]);
    expect(matchingComposerCommands("压缩")[0]?.allowsAttachments).toBe(false);
  });

  it("offers code security review only in Agent mode", () => {
    expect(matchingComposerCommands("安全", true).map((command) => command.id)).toEqual([
      "securityReview",
    ]);
    expect(matchingComposerCommands("security", false)).toEqual([]);
    expect(matchingComposerCommands("", true).map((command) => command.id)).toEqual([
      "mcp", "securityReview", "webSearch",
    ]);
  });

  it("reads the optional scope and accepts the bare project review command", () => {
    expect(securityReviewScope("/代码安全审查 src/auth.ts")).toBe("src/auth.ts");
    expect(securityReviewScope("/代码安全审查\r\n检查权限校验")).toBe("检查权限校验");
    expect(securityReviewScope("/代码安全审查")).toBe("");
    expect(securityReviewScope("/代码安全审查说明")).toBeNull();
  });

  it("strips only supported web search prefixes from the final question", () => {
    expect(webSearchCommandInput("/search OpenAI 最新新闻")).toEqual({
      content: "OpenAI 最新新闻",
      webSearchEnabled: true,
    });
    expect(webSearchCommandInput("/搜索OpenAI 最新新闻")).toEqual({
      content: "OpenAI 最新新闻",
      webSearchEnabled: true,
    });
    expect(webSearchCommandInput("/search")).toEqual({
      content: "",
      webSearchEnabled: true,
    });
    expect(webSearchCommandInput("/searching is not a command")).toEqual({
      content: "/searching is not a command",
      webSearchEnabled: false,
    });
    expect(webSearchCommandInput("普通消息")).toEqual({
      content: "普通消息",
      webSearchEnabled: false,
    });
  });
});
