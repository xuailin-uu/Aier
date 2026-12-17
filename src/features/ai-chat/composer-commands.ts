export type ComposerCommandId =
  | "contextCompression"
  | "imageGeneration"
  | "mcp"
  | "planMode"
  | "promptLibrary"
  | "securityReview"
  | "translation"
  | "webSearch";

export type ComposerCommand = {
  id: ComposerCommandId;
  trigger: string;
  label: string;
  description: string;
  keywords: readonly string[];
  generationKind: "chat" | "imageGeneration";
  allowsAttachments: boolean;
  promptPlaceholder: string;
};

export const securityReviewTrigger = "/代码安全审查";
export const planModeTrigger = "/计划模式";

export const composerCommands: readonly ComposerCommand[] = [
  {
    id: "mcp",
    trigger: "mcp",
    label: "MCP 服务",
    description: "选择已安装的 MCP 服务，并管理启用状态",
    keywords: ["mcp", "插件", "服务", "工具"],
    generationKind: "chat",
    allowsAttachments: true,
    promptPlaceholder: "输入消息…",
  },
  {
    id: "securityReview",
    trigger: securityReviewTrigger.slice(1),
    label: "代码安全审查",
    description: "审查当前项目，可以指定文件或模块",
    keywords: ["security", "review", "安全", "审查", "漏洞"],
    generationKind: "chat",
    allowsAttachments: false,
    promptPlaceholder: "直接发送以审查当前项目，或输入文件、模块和关注点…",
  },
  {
    id: "planMode",
    trigger: planModeTrigger.slice(1),
    label: "计划模式",
    description: "调查需求并生成可交给工程师执行的计划",
    keywords: ["plan", "计划", "规划", "方案"],
    generationKind: "chat",
    allowsAttachments: true,
    promptPlaceholder: "描述要规划的目标、范围或问题…",
  },
  {
    id: "contextCompression",
    trigger: "压缩",
    label: "压缩上下文",
    description: "使用当前模型提取会话关键信息并替代较早上下文",
    keywords: ["compress", "compact", "压缩", "上下文", "摘要", "记忆"],
    generationKind: "chat",
    allowsAttachments: false,
    promptPlaceholder: "直接发送以压缩当前会话…",
  },
  {
    id: "webSearch",
    trigger: "search",
    label: "网络搜索",
    description: "搜索网页、提取正文，并结合来源回答当前问题",
    keywords: ["search", "搜索", "联网", "网络", "网页", "新闻"],
    generationKind: "chat",
    allowsAttachments: true,
    promptPlaceholder: "输入需要联网搜索的问题…",
  },
  {
    id: "imageGeneration",
    trigger: "image",
    label: "生图",
    description: "根据提示词生成图片，或上传图片进行编辑",
    keywords: ["image", "generate", "图片", "绘图"],
    generationKind: "imageGeneration",
    allowsAttachments: true,
    promptPlaceholder: "描述你想生成的图片…",
  },
  {
    id: "promptLibrary",
    trigger: "prompt",
    label: "提示词",
    description: "搜索提示词库并将内容插入输入框",
    keywords: ["prompt", "prompts", "提示词", "模板", "指令"],
    generationKind: "chat",
    allowsAttachments: true,
    promptPlaceholder: "输入消息…",
  },
  {
    id: "translation",
    trigger: "translate",
    label: "翻译",
    description: "使用已配置的翻译供应商翻译输入内容",
    keywords: ["translate", "translation", "翻译", "译文"],
    generationKind: "chat",
    allowsAttachments: false,
    promptPlaceholder: "输入需要翻译的原文…",
  },
];

const webSearchPrefix = /^\/(?:search(?=$|\s)|搜索)/iu;

export function webSearchCommandInput(input: string): {
  content: string;
  webSearchEnabled: boolean;
} {
  const trimmed = input.trim();
  const match = webSearchPrefix.exec(trimmed);
  if (!match) {
    return { content: trimmed, webSearchEnabled: false };
  }
  return {
    content: trimmed.slice(match[0].length).trim(),
    webSearchEnabled: true,
  };
}

export function composerCommandQuery(input: string): string | null {
  if (!input.startsWith("/")) return null;
  const query = input.slice(1);
  return /\s/u.test(query) ? null : query.trim().toLocaleLowerCase("zh-CN");
}

export function composerSkillQuery(input: string): string | null {
  if (!input.startsWith("$")) return null;
  const query = input.slice(1);
  return /\s/u.test(query) ? null : query.toLowerCase();
}

export function isComposerSkillInvocation(input: string): boolean {
  return /^\s*(?:\/skill:[^\s]+|\$(?:project|user|configured-[\da-f]{12})\/[a-z0-9][a-z0-9-]{0,63})(?=\s|$)/u.test(input);
}

export function matchingComposerCommands(query: string): readonly ComposerCommand[] {
  return composerCommands.filter((command) => !query ||
    [command.trigger, command.label, ...command.keywords].some((value) =>
      value.toLocaleLowerCase("zh-CN").includes(query),
    ));
}

export function securityReviewScope(input: string): string | null {
  return commandScope(input, securityReviewTrigger);
}

function commandScope(input: string, trigger: string): string | null {
  const text = input.trimStart();
  if (!text.startsWith(trigger)) return null;
  const suffix = text.slice(trigger.length);
  if (!suffix) return "";
  return /^\s/u.test(suffix) ? suffix.replace(/^(?:\r\n|\s)/u, "") : null;
}

export function planModeInput(input: string): string | null {
  return commandScope(input, planModeTrigger)?.trim() ?? null;
}

// The stored reply retains its delimiters for copying. Markdown receives the body.
export function planModeMarkdown(content: string): string {
  return content.replace(
    /^\s*<proposed_plan>[ \t]*\r?\n([\s\S]*?)(?:\r?\n[ \t]*<\/proposed_plan>\s*)?$/u,
    "$1",
  );
}

export function composerCommand(id: ComposerCommandId | null): ComposerCommand | null {
  return composerCommands.find((command) => command.id === id) ?? null;
}

export function skillPrefix(content: string) {
  return isComposerSkillInvocation(content) ? content.match(/^\s*\S+\s?/u)?.[0] ?? "" : "";
}

export function messageCommand(content: string, kind: string, search: boolean) {
  const skill = skillPrefix(content);
  const plan = planModeInput(content);
  const review = securityReviewScope(content);
  if (kind === "imageGeneration" || kind === "translation") return { command: composerCommand(kind), content };
  if (search) return { command: composerCommand("webSearch"), content };
  if (skill) return { skill: skill.trim(), content: content.slice(skill.length) };
  if (plan !== null) return { command: composerCommand("planMode"), content: plan };
  if (review !== null) return { command: composerCommand("securityReview"), content: review };
  return { content };
}
