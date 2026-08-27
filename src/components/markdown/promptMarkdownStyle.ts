import type { Tokens, XMarkdownProps } from "@ant-design/x-markdown";

export const promptStyleDirectiveName = "prompt-style";

export const promptTextColors = [
  { key: null, label: "默认字体颜色" },
  { key: "pink", label: "粉色" },
  { key: "red", label: "红色" },
  { key: "orange", label: "橙色" },
  { key: "amber", label: "琥珀色" },
  { key: "green", label: "绿色" },
  { key: "blue", label: "蓝色" },
  { key: "purple", label: "紫色" },
] as const;

export const promptBackgroundColors = [
  { key: null, label: "默认背景颜色" },
  { key: "gray-light", label: "浅灰色" },
  { key: "red-light", label: "浅红色" },
  { key: "orange-light", label: "浅橙色" },
  { key: "yellow-light", label: "浅黄色" },
  { key: "green-light", label: "浅绿色" },
  { key: "blue-light", label: "浅蓝色" },
  { key: "purple-light", label: "浅紫色" },
  { key: "gray", label: "灰色" },
  { key: "gray-dark", label: "深灰色" },
  { key: "red", label: "红色" },
  { key: "orange", label: "橙色" },
  { key: "yellow", label: "黄色" },
  { key: "green", label: "绿色" },
  { key: "blue", label: "蓝色" },
  { key: "purple", label: "紫色" },
] as const;

export type PromptTextColor = Exclude<(typeof promptTextColors)[number]["key"], null>;
export type PromptBackgroundColor = Exclude<
  (typeof promptBackgroundColors)[number]["key"],
  null
>;

function normalizeColorKey<T extends string>(
  value: unknown,
  options: readonly { key: T | null }[],
): T | null {
  if (typeof value !== "string") return null;
  return options.some((option) => option.key === value) ? value as T : null;
}

export function normalizePromptTextColor(value: unknown): PromptTextColor | null {
  return normalizeColorKey(value, promptTextColors);
}

export function normalizePromptBackgroundColor(value: unknown): PromptBackgroundColor | null {
  return normalizeColorKey(value, promptBackgroundColors);
}

type XMarkdownExtension = NonNullable<
  NonNullable<XMarkdownProps["config"]>["extensions"]
>[number];

type PromptStyleToken = Tokens.Generic & {
  backgroundColor: PromptBackgroundColor | null;
  color: PromptTextColor | null;
  text: string;
  tokens: Tokens.Generic[];
};

function promptStyleAttributes(source: string): {
  backgroundColor: PromptBackgroundColor | null;
  color: PromptTextColor | null;
} {
  const attributes: Record<string, string> = {};
  const attributePattern =
    /(?:^|\s+)(color|background)\s*=\s*(?:"([^"]*)"|'([^']*)'|([^\s]+))/gu;
  let match = attributePattern.exec(source);

  while (match) {
    const key = match[1];
    if (key) attributes[key] = match[2] ?? match[3] ?? match[4] ?? "";
    match = attributePattern.exec(source);
  }

  return {
    backgroundColor: normalizePromptBackgroundColor(attributes.background),
    color: normalizePromptTextColor(attributes.color),
  };
}

export const promptStyleXMarkdownExtensions: XMarkdownExtension[] = [{
  level: "inline",
  name: "promptStyle",
  renderer(token) {
    const promptStyleToken = token as PromptStyleToken;
    const content = this.parser.parseInline(promptStyleToken.tokens);
    if (!promptStyleToken.color && !promptStyleToken.backgroundColor) return content;

    return `<span data-prompt-style="true"${
      promptStyleToken.color
        ? ` data-prompt-text-color="${promptStyleToken.color}"`
        : ""
    }${
      promptStyleToken.backgroundColor
        ? ` data-prompt-background-color="${promptStyleToken.backgroundColor}"`
        : ""
    }>${content}</span>`;
  },
  start(source) {
    const index = source.indexOf(`:${promptStyleDirectiveName}[`);
    return index >= 0 ? index : undefined;
  },
  tokenizer(source) {
    const match = /^:prompt-style\[([^\]\n]*)\]\{([^}\n]*)\}/u.exec(source);
    if (!match) return undefined;

    const text = match[1] ?? "";
    const style = promptStyleAttributes(match[2] ?? "");
    return {
      ...style,
      raw: match[0],
      text,
      tokens: this.lexer.inlineTokens(text),
      type: "promptStyle",
    } as PromptStyleToken;
  },
}];
