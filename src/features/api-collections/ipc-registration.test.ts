import { readFileSync } from "node:fs";
import { describe, expect, it } from "vitest";

describe("collection native IPC registration", () => {
  it("declares generated collection commands in the native application manifest", () => {
    const bindings = readFileSync(new URL("../../lib/ipc/bindings.ts", import.meta.url), "utf8");
    const manifest = readFileSync(new URL("../../../src-tauri/build.rs", import.meta.url), "utf8");
    const permissions = readFileSync(new URL("../../../src-tauri/permissions/default.toml", import.meta.url), "utf8");
    const invoked = [...bindings.matchAll(/__TAURI_INVOKE\("([a-z_]+)"/g)].map(match => match[1]!).filter(name => name.includes("api_collection_") || /^(get|list|save|mutate)_capture_history/.test(name));
    const declared = new Set([...manifest.matchAll(/"([a-z_]+)"/g)].map(match => match[1]));
    expect(invoked.length).toBeGreaterThan(0);
    expect(invoked.filter(name => !declared.has(name))).toEqual([]);
    expect(invoked.filter(name => !permissions.includes(`"allow-${name.replaceAll("_", "-")}"`))).toEqual([]);
  });
});
