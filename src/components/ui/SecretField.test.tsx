import { renderToStaticMarkup } from "react-dom/server";
import { describe, expect, it } from "vitest";
import { SecretField } from "./SecretField";

describe("凭据编辑", () => {
  it("密码忽略预览，默认全遮盖且没有复制入口", () => {
    const view = renderToStaticMarkup(
      <SecretField password label="应用密码" saved={{ type: "cloudPassword" }} preview="不应出现" />,
    );
    expect(view).toContain('type="password"');
    expect(view).toContain('placeholder="••••••"');
    expect(view).toContain('aria-label="查看应用密码"');
    expect(view).not.toContain("不应出现");
    expect(view).not.toContain("复制");
  });

  it("API Key 的脱敏预览仅作占位，不当成待提交的值", () => {
    const view = renderToStaticMarkup(
      <SecretField label="API Key" saved={{ type: "firecrawl" }} preview="abcdef••••••wxyz" />,
    );
    expect(view).toContain('placeholder="abcdef••••••wxyz"');
    expect(view).not.toContain('value="abcdef');
    expect(view).toContain('aria-label="复制 API Key"');
  });
});
