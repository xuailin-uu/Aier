import { renderToStaticMarkup } from "react-dom/server";
import { describe, expect, it } from "vitest";
import { Star } from "lucide-react";

import { SettingsEntry, SettingsGroup, SettingsNumberRow } from "./Settings";

describe("设置列表与偏好", () => {
  it("单一配置只显示配置入口，多操作才显示更多按钮", () => {
    const props = { name: "研发库", detail: "未配置", icon: <Star />, onEdit: () => undefined };
    const single = renderToStaticMarkup(<SettingsEntry {...props} />);
    expect(single).toContain('aria-label="配置 研发库"');
    expect(single).not.toContain("更多操作");
    const multiple = renderToStaticMarkup(
      <SettingsEntry {...props} isDefault actions={[{ label: "设为默认", icon: Star, run: props.onEdit }]} />,
    );
    expect(multiple).toContain('aria-label="研发库 更多操作"');
    expect(multiple).toContain("默认");
    expect(multiple).toContain('data-slot="context-menu-trigger"');
  });

  it("数值偏好带有边界和可访问名称，禁用时不暴露额外保存按钮", () => {
    const markup = renderToStaticMarkup(
      <SettingsGroup title="搜索偏好">
        <SettingsNumberRow title="保留结果数" description="最多 20 条" min={1} max={20}
          value={8} disabled onCommit={() => undefined} />
      </SettingsGroup>,
    );
    expect(markup).toContain('aria-label="保留结果数"');
    expect(markup).toContain('min="1"');
    expect(markup).toContain('max="20"');
    expect(markup).toContain('value="8"');
    expect(markup).toContain("disabled");
    expect(markup).not.toContain("<button");
  });
});
