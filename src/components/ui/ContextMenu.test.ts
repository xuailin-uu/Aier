/// <reference types="node" />

import { readFileSync } from "node:fs";

import { describe, expect, it } from "vitest";

const contextMenuSource = readFileSync(new URL("./ContextMenu.tsx", import.meta.url), "utf8");
const appCss = readFileSync(new URL("../../styles/app.css", import.meta.url), "utf8");
const tokensCss = readFileSync(new URL("../../styles/tokens.css", import.meta.url), "utf8");

describe("context menu destructive item styles", () => {
  it("keeps destructive items red in default, hover, and focus states", () => {
    expect(contextMenuSource).toContain(
      "data-[variant=destructive]:text-menu-item-destructive-foreground",
    );
    expect(contextMenuSource).toContain(
      "data-[variant=destructive]:hover:bg-menu-item-destructive-hover-background",
    );
    expect(contextMenuSource).toContain(
      "data-[variant=destructive]:hover:text-menu-item-destructive-foreground",
    );
    expect(contextMenuSource).toContain(
      "data-[variant=destructive]:focus:bg-menu-item-destructive-hover-background",
    );
    expect(contextMenuSource).toContain(
      "data-[variant=destructive]:focus:text-menu-item-destructive-foreground",
    );
    expect(contextMenuSource).not.toContain(
      "data-[variant=destructive]:hover:text-menu-item-hover-foreground",
    );
  });

  it("uses the requested light hover color and a dark-theme red treatment", () => {
    expect(tokensCss).toContain("--menu-item-destructive-hover-background: #fde6e7;");
    expect(tokensCss).toContain("--menu-item-destructive-foreground: var(--destructive);");
    expect(tokensCss).toContain(
      "--menu-item-destructive-hover-background: color-mix(in oklab, var(--destructive) 20%, var(--menu-background));",
    );
    expect(appCss).toContain(
      "--color-menu-item-destructive-hover-background: var(--menu-item-destructive-hover-background);",
    );
  });
});
