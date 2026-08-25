import { describe, expect, it } from "vitest";

import type { EnvironmentVariableRow } from "../../lib/ipc/bindings";
import { directDirectoryValue, filterEnvironmentRows, movePathEntry, splitPathEntries } from "./model";

const rows: EnvironmentVariableRow[] = [
  {
    rowId: "user:path",
    scope: "windowsUser",
    sourceLabel: "Windows 用户",
    distribution: null,
    name: "Path",
    value: "C:\\Tools;D:\\SDK",
    valueKind: "expandableString",
    isPath: true,
    redacted: false,
    editable: true,
  },
  {
    rowId: "wsl:home",
    scope: "wsl",
    sourceLabel: "WSL · Ubuntu",
    distribution: "Ubuntu",
    name: "HOME",
    value: "/home/dev",
    valueKind: "string",
    isPath: false,
    redacted: false,
    editable: true,
  },
];

describe("environment variable model", () => {
  it("filters by name, value and source", () => {
    expect(filterEnvironmentRows(rows, "ubuntu")).toEqual([rows[1]]);
    expect(filterEnvironmentRows(rows, "D:\\SDK")).toEqual([rows[0]]);
  });

  it("splits and reorders Path without changing entry text", () => {
    const entries = splitPathEntries(rows[0]!.value, "windowsUser");
    expect(entries).toEqual(["C:\\Tools", "D:\\SDK"]);
    expect(movePathEntry(entries, 1, 0)).toEqual(["D:\\SDK", "C:\\Tools"]);
  });

  it("only exposes direct absolute directory values", () => {
    expect(directDirectoryValue("C:\\Tools", "windowsUser")).toBe("C:\\Tools");
    expect(directDirectoryValue("%USERPROFILE%\\bin", "windowsUser")).toBeNull();
    expect(directDirectoryValue("/home/dev", "wsl")).toBe("/home/dev");
    expect(directDirectoryValue("relative/bin", "wsl")).toBeNull();
  });
});
