import { renderToStaticMarkup } from "react-dom/server";
import { describe, expect, it } from "vitest";
import type { CaptureSummary } from "../../lib/ipc/bindings";
import { captureSearchPattern, renderCaptureCells } from "./capture-cells";

const capture: CaptureSummary = {
  id: 1, method: "GET", url: "https://localhost:443/Users?q=users", status: 200,
  serverAddress: "127.0.0.1:443", application: "browser.exe", collectionSource: null,
  protocol: "HTTP/2", contentType: "application/json", state: "completed",
  startedAt: "2026-12-16T00:00:00Z", durationMs: 50, size: 100, favorite: false, highlight: "none",
};

function cells(search: string, row = capture) {
  return renderToStaticMarkup(<table><tbody><tr>{renderCaptureCells(row, captureSearchPattern(search))}</tr></tbody></table>);
}

describe("capture search highlights", () => {
  it("marks every literal match while preserving capitalization", () => {
    expect(cells(" users ")).toContain("/<mark>Users</mark>?q=<mark>users</mark>");
    expect(cells("?q=")).toContain("<mark>?q=</mark>");
    expect(cells(".*")).not.toContain("<mark>");
    expect(cells("   ")).not.toContain("<mark>");
  });
  it.each(["GET", "200", "127.0.0.1", "browser.exe"])("marks %s in searchable columns", value => {
    expect(cells(value.toLowerCase())).toContain(`<mark>${value}</mark>`);
  });
  it("exposes matching ports only during search and escapes captured markup", () => {
    expect(cells(":443").match(/<mark>:443<\/mark>/g)).toHaveLength(2);
    expect(cells("")).not.toContain(":443");
    expect(cells("<b>", { ...capture, application: "<b>" })).toContain("<mark>&lt;b&gt;</mark>");
  });
});
