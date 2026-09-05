import { readFileSync } from "node:fs";
import { beforeEach, describe, expect, it, vi } from "vitest";

const { success } = vi.hoisted(() => ({ success: vi.fn() }));

vi.mock("sonner", () => ({
  Toaster: () => null,
  toast: { success },
}));

import { severeToastClassName, showSaveSuccessToast } from "./Sonner";

const sonnerSource = readFileSync(new URL("./Sonner.tsx", import.meta.url), "utf8");
const appStyles = readFileSync(new URL("../../styles/app.css", import.meta.url), "utf8");
const tokens = readFileSync(new URL("../../styles/tokens.css", import.meta.url), "utf8");

describe("保存成功 Toast", () => {
  beforeEach(() => success.mockReset());

  it("复用 Sonner 并以顶部居中的紧凑反馈展示", () => {
    showSaveSuccessToast("配置已保存。");

    expect(success).toHaveBeenCalledWith("配置已保存。", {
      id: "app-save-success",
      closeButton: false,
      duration: 1_800,
    });
  });

  it("使用中性表面与文本层级，仅在图标和严重侧边框使用语义色", () => {
    expect(severeToastClassName).toBe("app-toast--severe");
    expect(sonnerSource).toMatch(/"--success-bg":\s*"var\(--popover\)"/);
    expect(sonnerSource).toMatch(/"--warning-bg":\s*"var\(--popover\)"/);
    expect(sonnerSource).toMatch(/"--error-bg":\s*"var\(--popover\)"/);
    expect(tokens).toContain("--popover: oklch(1 0 0);");
    expect(tokens).toContain("--popover: var(--card);");
    expect(appStyles).toMatch(/\[data-title\][^}]*color:\s*var\(--popover-foreground\);/s);
    expect(appStyles).toMatch(/\[data-description\][^}]*color:\s*var\(--muted-foreground\);/s);
    expect(appStyles).toMatch(/data-type="success"[^}]*\[data-icon\][^}]*color:\s*var\(--success\);/s);
    expect(tokens).toMatch(/--success:\s*oklch\([^;]+146\);/);
    expect(appStyles).toMatch(/app-toast--severe\[data-type="warning"\][^}]*border-left-width:\s*3px;/s);
    expect(appStyles).toMatch(/app-toast--severe\[data-type="error"\][^}]*border-left-width:\s*3px;/s);
  });

  it("将所有 Toast 的全局位置固定为顶部居中", () => {
    expect(sonnerSource).toContain('position="top-center"');
    expect(sonnerSource).toContain('offset={{ top: "15vh" }}');
    expect(sonnerSource).toContain('mobileOffset={{ top: "15vh"');
    expect(sonnerSource).toContain('toastOptions={{ ...toastOptions, className: toastClassName }}');
    expect(appStyles).toContain(
      '.app-toaster [data-sonner-toast].app-toast[data-styled="true"]',
    );
    expect(sonnerSource).not.toContain('position="bottom-right"');
  });
});
