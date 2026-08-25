import remarkDirective from "remark-directive";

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

type PromptMarkdownNode = {
  attributes?: unknown;
  children?: PromptMarkdownNode[];
  data?: Record<string, unknown>;
  name?: unknown;
  type: string;
};

function isRecord(value: unknown): value is Record<string, unknown> {
  return typeof value === "object" && value !== null && !Array.isArray(value);
}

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

function transformPromptStyleNode(node: PromptMarkdownNode): void {
  node.children?.forEach(transformPromptStyleNode);

  if (node.type !== "textDirective" || node.name !== promptStyleDirectiveName) return;
  const attributes = isRecord(node.attributes) ? node.attributes : {};
  const color = normalizePromptTextColor(attributes.color);
  const backgroundColor = normalizePromptBackgroundColor(attributes.background);
  if (!color && !backgroundColor) return;

  node.data = {
    ...node.data,
    hName: "span",
    hProperties: {
      dataPromptStyle: "true",
      ...(color ? { dataPromptTextColor: color } : {}),
      ...(backgroundColor ? { dataPromptBackgroundColor: backgroundColor } : {}),
    },
  };
}

export function promptStyleDirectiveRenderer() {
  return (tree: unknown) => {
    if (isRecord(tree) && typeof tree.type === "string") {
      transformPromptStyleNode(tree as PromptMarkdownNode);
    }
  };
}

export const promptStyleRemarkPlugins = [remarkDirective, promptStyleDirectiveRenderer] as const;
