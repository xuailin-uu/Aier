import { describe, expect, it } from "vitest";

import { decidePaste, encodePaste, isMultilinePaste, normalizePaste, terminalClipboardAction } from "./paste-policy";

describe("多行粘贴策略", () => {
  it("统一 CRLF 并识别多行内容", () => {
    expect(normalizePaste("one\r\ntwo\rthree")).toBe("one\ntwo\nthree");
    expect(isMultilinePaste("one\r\ntwo")).toBe(true);
  });

  it("键盘回车不会被识别为多行粘贴", () => {
    expect(isMultilinePaste("\r")).toBe(false);
    expect(isMultilinePaste("\n")).toBe(false);
    expect(isMultilinePaste("\r\n")).toBe(false);
    expect(isMultilinePaste("\n\n")).toBe(true);
  });

  it("PowerShell 仅插入 bracketed paste 且去掉末尾换行", () => {
    const decision = decidePaste("Get-ChildItem\r\nGet-Date\r\n", "powerShell7", {
      commandBlocks: true,
      cwdTracking: true,
      exitCode: true,
      bracketedPaste: true,
    });
    expect(decision.requiresExecution).toBe(false);
    expect(encodePaste(decision)).toBe("\u001b[200~Get-ChildItem\nGet-Date\u001b[201~");
  });

  it("CMD 明确转换为粘贴并执行", () => {
    const decision = decidePaste("echo one\necho two", "cmd", {
      commandBlocks: true,
      cwdTracking: true,
      exitCode: false,
      bracketedPaste: false,
    });
    expect(decision.requiresExecution).toBe(true);
    expect(decision.warning).toContain("CMD");
    expect(encodePaste(decision)).toBe("echo one\recho two\r");
  });
});

it("只在存在选区时接管 Ctrl+C，粘贴使用预览流程，保留 AltGr 与输入法", () => {
  const ctrl = { key: "c", ctrlKey: true, altKey: false, metaKey: false, isComposing: false };
  expect(terminalClipboardAction(ctrl, true)).toBe("copy");
  expect(terminalClipboardAction(ctrl, false)).toBeNull();
  expect(terminalClipboardAction({ ...ctrl, key: "V" }, false)).toBe("paste");
  expect(terminalClipboardAction({ ...ctrl, key: "v", altKey: true }, true)).toBeNull();
  expect(terminalClipboardAction({ ...ctrl, isComposing: true }, true)).toBeNull();
});
