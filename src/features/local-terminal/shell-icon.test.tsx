import { renderToStaticMarkup } from "react-dom/server";
import { describe, expect, it } from "vitest";
import { ShellIcon } from "./ShellIcon";

describe("终端标签图标", () => {
  it("本地和远程连接分别使用 Shell 和 SSH 默认色", () => {
    expect(renderToStaticMarkup(<ShellIcon kind="bash" />)).toContain("var(--decorative-green)");
    expect(renderToStaticMarkup(<ShellIcon kind="bash" remote />)).toContain("var(--decorative-cyan)");
  });

  it("用户设置的资产颜色覆盖本地和远程图标的默认色", () => {
    for (const remote of [true, false]) {
      const icon = renderToStaticMarkup(<ShellIcon kind="cmd" remote={remote} iconColor="rose" />);
      expect(icon).toContain("var(--decorative-rose)");
    }
  });
});
