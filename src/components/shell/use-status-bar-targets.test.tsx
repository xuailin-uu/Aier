import { renderToStaticMarkup } from "react-dom/server";
import { MemoryRouter } from "react-router-dom";
import { afterEach, describe, expect, it, vi } from "vitest";
import { useStatusBarTargets } from "./use-status-bar-targets";

function StatusProbe({ path, enabled }: { path: string; enabled: boolean }) {
  const targets = useStatusBarTargets(path, enabled);
  return <output>{targets ? `${targets.left.textContent}|${targets.right.textContent}` : "none"}</output>;
}

function renderStatus(route: string, path = "/files/drafts", enabled = true) {
  return renderToStaticMarkup(<MemoryRouter initialEntries={[route]}><StatusProbe path={path} enabled={enabled} /></MemoryRouter>);
}

function slots(right = true) {
  vi.stubGlobal("document", {
    getElementById: (id: string) => id === "bottom-status-bar-left-slot"
      ? { textContent: "left" }
      : right && id === "bottom-status-bar-right-slot" ? { textContent: "right" } : null,
  });
}

afterEach(() => vi.unstubAllGlobals());

describe("global status bar ownership", () => {
  it("exposes both slots to the current main page", () => {
    slots();
    expect(renderStatus("/files/drafts")).toContain("left|right");
  });

  it.each(["/database", "/api", "/terminal/local", "/settings/appearance", "/workspace/empty"])(
    "does not expose another cached page's slots on %s",
    route => {
      slots();
      expect(renderStatus(route)).toContain("none");
    },
  );

  it("does not publish an inactive internal view on the same route", () => {
    slots();
    expect(renderStatus("/api", "/api", false)).toContain("none");
  });

  it("waits for both slots instead of exposing a partial status bar", () => {
    slots(false);
    expect(renderStatus("/files/drafts")).toContain("none");
  });

  it("supports rendering before a document is available", () => {
    vi.stubGlobal("document", undefined);
    expect(renderStatus("/files/drafts")).toContain("none");
  });
});
