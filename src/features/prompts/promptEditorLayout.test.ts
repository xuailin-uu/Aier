/// <reference types="node" />

import { readFileSync } from "node:fs";

import { describe, expect, it } from "vitest";

const editorSource = readFileSync(new URL("./PromptEditorPage.tsx", import.meta.url), "utf8");
const appCss = readFileSync(new URL("../../styles/app.css", import.meta.url), "utf8");

describe("prompt editor layout", () => {
  it("keeps the preview tab independently scrollable", () => {
    expect(editorSource).toContain(
      '<Tabs.Content className="prompt-editor-page__preview-panel" value="preview">',
    );
    expect(appCss).toMatch(
      /\.prompt-editor-page__workspace \[role="tabpanel"\]\.prompt-editor-page__preview-panel\s*\{[^}]*overflow-x: hidden;[^}]*overflow-y: auto;[^}]*overscroll-behavior: contain;/s,
    );
  });
});
