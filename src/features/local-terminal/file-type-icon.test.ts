import { describe, expect, it } from "vitest";

import { fileVisualKind } from "./FileTypeIcon";

describe("文件类型图标", () => {
  it("按目录、扩展名和常见点文件选择图标", () => {
    expect(fileVisualKind("src", true)).toBe("folder");
    expect(fileVisualKind("app.tsx", false)).toBe("typescript");
    expect(fileVisualKind("package.json", false)).toBe("json");
    expect(fileVisualKind(".bashrc", false)).toBe("shell");
    expect(fileVisualKind("data.sqlite3", false)).toBe("database");
    expect(fileVisualKind("unknown.binary", false)).toBe("generic");
  });
});
