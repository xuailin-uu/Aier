import { describe, expect, it } from "vitest";

import {
  composerCommandQuery,
  composerSkillQuery,
  isComposerSkillInvocation,
  messageCommand,
  matchingComposerCommands,
  planModeInput,
  securityReviewScope,
  webSearchCommandInput,
} from "./composer-commands";

describe("composer commands", () => {
  it("matches a leading Skill token and keeps loaded Skill requests as new turns", () => {
    expect(composerSkillQuery("$")).toBe("");
    expect(composerSkillQuery("$PRO")).toBe("pro");
    expect(composerSkillQuery("$project/report use last month's numbers")).toBeNull();
    expect(isComposerSkillInvocation("$project/report use last month's numbers")).toBe(true);
    expect(isComposerSkillInvocation("/skill:report check the result")).toBe(true);
    expect(isComposerSkillInvocation("$env:USERPROFILE")).toBe(false);
  });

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

  it("offers all shortcuts in the unified composer", () => {
    expect(matchingComposerCommands("安全").map((command) => command.id)).toEqual([
      "securityReview",
    ]);
    expect(matchingComposerCommands("").map((command) => command.id)).toEqual([
      "mcp", "securityReview", "planMode", "contextCompression", "webSearch", "imageGeneration",
      "promptLibrary", "translation",
    ]);
  });

  it("offers planning and reads the exact slash prefix", () => {
    expect(matchingComposerCommands("plan").map((command) => command.id)).toEqual(["planMode"]);
    expect(planModeInput("/计划模式 整理项目结构")).toBe("整理项目结构");
    expect(planModeInput("  /计划模式\r\n调查现状\n制定计划")).toBe("调查现状\n制定计划");
    expect(planModeInput("/计划模式 \n ")).toBe("");
    expect(planModeInput("/计划模式介绍")).toBeNull();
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

it("retains command identity in sent messages without duplicating prefixes", () => {
  expect(messageCommand("$project/report check", "chat", false)).toEqual({ skill: "$project/report", content: "check" });
  expect(messageCommand("/计划模式\n调查", "chat", false).command?.id).toBe("planMode");
  expect(messageCommand("/代码安全审查\nsrc", "chat", false).content).toBe("src");
  expect(messageCommand("新闻", "chat", true).command?.id).toBe("webSearch");
  expect(messageCommand("文本", "translation", false).command?.id).toBe("translation");
  expect(messageCommand("普通提示词", "chat", false)).toEqual({ content: "普通提示词" });
});
