export type ComposerCommandId =
  | "contextCompression"
  | "imageGeneration"
  | "mcp"
  | "promptLibrary"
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

export function matchingComposerCommands(query: string): readonly ComposerCommand[] {
  if (!query) return composerCommands;
  return composerCommands.filter((command) =>
    [command.trigger, command.label, ...command.keywords].some((value) =>
      value.toLocaleLowerCase("zh-CN").includes(query),
    ),
  );
}

export function composerCommand(id: ComposerCommandId | null): ComposerCommand | null {
  return composerCommands.find((command) => command.id === id) ?? null;
}
