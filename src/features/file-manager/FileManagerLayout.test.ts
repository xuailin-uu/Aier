/// <reference types="node" />

import { readFileSync } from "node:fs";

import { describe, expect, it } from "vitest";

const appShellSource = readFileSync(
  new URL("../../components/shell/AppShell.tsx", import.meta.url),
  "utf8",
);
const fileManagerSource = readFileSync(new URL("./FileManagerPage.tsx", import.meta.url), "utf8");

describe("file manager layout integration", () => {
  it("renders search results inside the left current-directory pane", () => {
    const columnsStart = fileManagerSource.indexOf('<section className="file-manager-columns">');
    const searchPaneStart = fileManagerSource.indexOf(
      '<section className="file-entry-pane file-entry-pane--search"',
      columnsStart,
    );
    const searchResultsStart = fileManagerSource.indexOf("<FileSearchResults", searchPaneStart);

    expect(columnsStart).toBeGreaterThan(-1);
    expect(searchPaneStart).toBeGreaterThan(columnsStart);
    expect(searchResultsStart).toBeGreaterThan(searchPaneStart);
  });

  it("uses the global status bar slots without a route-label placeholder", () => {
    expect(appShellSource).toContain('id="bottom-status-bar-left-slot"');
    expect(appShellSource).toContain('id="bottom-status-bar-right-slot"');
    expect(appShellSource).not.toContain("bottom-status-bar__route");
    expect(fileManagerSource).toContain("createPortal(");
    expect(fileManagerSource).not.toContain('className="file-manager-statusbar"');
  });
});
