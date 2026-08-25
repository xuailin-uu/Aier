export type ComposerCommandId = "imageGeneration";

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
    id: "imageGeneration",
    trigger: "image",
    label: "生图",
    description: "根据提示词生成图片，或上传图片进行编辑",
    keywords: ["image", "generate", "图片", "绘图"],
    generationKind: "imageGeneration",
    allowsAttachments: true,
    promptPlaceholder: "描述你想生成的图片…",
  },
];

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
