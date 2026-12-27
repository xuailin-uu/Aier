import { renderToStaticMarkup } from "react-dom/server";
import { expect, it } from "vitest";
import { MemoryRouter } from "react-router-dom";
import { WorkspaceProtectionProvider } from "../../../components/shell/WorkspaceProtection";

import { PromptMetadataTable } from "../../prompts/metadata";

function categoryPage(kind: "teamCategory" | "category" | "tag") {
  return renderToStaticMarkup(
    <MemoryRouter initialEntries={[kind === "teamCategory" ? "/ai/chat" : "/ai/prompt"]}>
      <WorkspaceProtectionProvider>
        <PromptMetadataTable kind={kind} items={[]} counts={new Map()} query="" busy={false} onCommit={async () => {}} />
      </WorkspaceProtectionProvider>
    </MemoryRouter>,
  );
}

it("团队分类显示智能体数量，不展示未记录的更新时间或提示词文案", () => {
  const html = categoryPage("teamCategory");
  expect(html).toContain("新建分类");
  expect(html).toContain("智能体数量");
  expect(html).not.toMatch(/更新时间|提示词/);
});

it.each(["category", "tag"] as const)("提示词 %s 保留提示词数量和更新时间", kind => {
  const html = categoryPage(kind);
  expect(html).toContain(kind === "category" ? "新建分类" : "新建标签");
  expect(html).toContain("提示词数量");
  expect(html).toContain("更新时间");
  expect(html).not.toContain("智能体数量");
});
