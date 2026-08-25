import { describe, expect, it } from "vitest";

import { resolveVscodeFileIconKey } from "../../components/file-icons";

describe("文件类型图标", () => {
  it("按目录、专用文件名、复合扩展名和普通扩展名选择 vscode-icons 图标", () => {
    expect(resolveVscodeFileIconKey("src", true)).toBe("folder-src");
    expect(resolveVscodeFileIconKey("app.tsx", false)).toBe("react-ts");
    expect(resolveVscodeFileIconKey("types.d.ts", false)).toBe("typescript-def");
    expect(resolveVscodeFileIconKey("package.json", false)).toBe("npm");
    expect(resolveVscodeFileIconKey("pnpm-lock.yaml", false)).toBe("pnpm");
    expect(resolveVscodeFileIconKey(".bashrc", false)).toBe("shell");
    expect(resolveVscodeFileIconKey(".env.local", false)).toBe("dotenv");
    expect(resolveVscodeFileIconKey("data.sqlite3", false)).toBe("sqlite");
    expect(resolveVscodeFileIconKey("unknown.binary", false)).toBe("file");
  });
});
