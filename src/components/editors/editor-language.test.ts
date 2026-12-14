import { describe, expect, it } from "vitest";
import { fileLanguage } from "./editor-language";

describe("editor file languages", () => {
  it.each([
    ["D:\\src\\app.TSX", "TSX"],
    ["/home/demo/config.json", "JSON"],
    ["/opt/services/Dockerfile", "Dockerfile"],
    ["profile.ps1", "PowerShell"],
    ["demo.psm1", "PowerShell"],
    [".bashrc", "Shell"],
    ["app.zsh", "Shell"],
    ["tools.PY", "Python"],
    ["index.mts", "TypeScript"],
  ])("recognizes %s", (name, language) => {
    expect(fileLanguage(name)?.name).toBe(language);
  });

  it("leaves unknown extensions as editable plain text", () => {
    expect(fileLanguage("script.ts.unknown")).toBeNull();
  });
});
