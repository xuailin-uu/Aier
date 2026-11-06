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
  {
    rowId: "system:temp",
    scope: "windowsSystem",
    sourceLabel: "Windows 系统",
    distribution: null,
    name: "TEMP",
    value: "C:\\Windows\\Temp",
    valueKind: "expandableString",
    isPath: false,
    redacted: false,
    editable: true,
  },
];

describe("environment variable model", () => {
  it("filters Windows rows by scope, name and value", () => {
    expect(filterEnvironmentRows(rows, "", "windowsUser")).toEqual([rows[0]]);
    expect(filterEnvironmentRows(rows, "", "windowsSystem")).toEqual([rows[2]]);
    expect(filterEnvironmentRows(rows, "D:\\SDK", "windowsUser")).toEqual([rows[0]]);
    expect(filterEnvironmentRows(rows, "D:\\SDK", "windowsSystem")).toEqual([]);
  });

  it("shows both Windows sources by default without including WSL", () => {
    expect(filterEnvironmentRows(rows, "", "all")).toEqual([rows[0], rows[2]]);
    expect(filterEnvironmentRows(rows, "temp", "all")).toEqual([rows[2]]);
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
