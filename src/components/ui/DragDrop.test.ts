import { readFileSync } from "node:fs";
import { describe, expect, it } from "vitest";

const sortEntrypoints = [
  "../shell/WorkspaceTabs.tsx",
  "../../features/ai-chat/AiChatSidebar.tsx",
  "../../features/ai-chat/AgentMessageQueuePanel.tsx",
  "../../features/ai-settings/AiModelsPage.tsx",
  "../../features/environment-variables/EnvironmentPathManager.tsx",
  "../../features/port-processes/PortProcessesPage.tsx",
  "../../features/database/TableDesignDialog.tsx",
  "../../features/prompts/PromptLibraryPage.tsx",
  "../../features/overview/OverviewPage.tsx",
];

const moveEntrypoints = [
  "../../features/api-collections/CollectionSidebar.tsx",
  "../../features/cloud-documents/CloudDocumentTree.tsx",
  "../../features/local-terminal/AssetViews.tsx",
];

describe("shared drag preview wiring", () => {
  it("renders the preview from the common drag context", () => {
    const shared = readFileSync(new URL("./DragDrop.tsx", import.meta.url), "utf8");
    expect(shared).toMatch(/<DndContext[\s\S]*<DragPreview\s*\/>[\s\S]*<\/DndContext>/);
    expect(shared).toContain('data-slot="drag-preview"');
  });

  it.each(sortEntrypoints)("%s registers labels and uses the shared sorting placeholder", (path) => {
    const source = readFileSync(new URL(path, import.meta.url), "utf8");
    expect(source).toContain("<DragDropContext");
    expect(source).toContain("useSortableDrag({");
    expect(source).toMatch(/data-drag-source=\{(?:sortable\.)?dragSource\}/);
    expect(source).not.toMatch(/data-drag-source=\{[^}]*"inline"/);
  });

  it.each(moveEntrypoints)("%s registers its movable items with the shared preview", (path) => {
    const source = readFileSync(new URL(path, import.meta.url), "utf8");
    expect(source).toContain("useDraggableItem({");
    expect(source).toMatch(/data-drag-source=\{\w+\.dragSource\}/);
  });
});
