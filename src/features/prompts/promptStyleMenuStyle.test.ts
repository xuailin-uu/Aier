/// <reference types="node" />

import { readFileSync } from "node:fs";

import { describe, expect, it } from "vitest";

const appCss = readFileSync(new URL("../../styles/app.css", import.meta.url), "utf8");
const promptMarkdownSource = readFileSync(new URL("./PromptMarkdown.tsx", import.meta.url), "utf8");

describe("prompt style menu presentation", () => {
  it("keeps explicit spacing between labels and color grids", () => {
    expect(appCss).toMatch(
      /\.prompt-markdown-style-menu__section legend\s*\{[^}]*margin: 0 0 var\(--space-2\);/s,
    );
  });

  it("uses one selected color border instead of a border plus outline", () => {
    expect(appCss).toMatch(
      /\.prompt-markdown-style-menu__background-color\[aria-pressed="true"\]\s*\{[^}]*border-width: 2px;[^}]*outline: 0;/s,
    );
  });

  it("shrinks the A glyph by ten percent inside the native toolbar icon canvas", () => {
    expect(promptMarkdownSource).toContain('transform="translate(1.2 1.2) scale(0.9)"');
    expect(appCss).toMatch(
      /\[data-toolbar-item="prompt-style"\]\.active svg\s*\{[^}]*width: 1\.5rem;[^}]*height: 1\.5rem;/s,
    );
  });
});
