import { renderToStaticMarkup } from "react-dom/server";
import { describe, expect, it } from "vitest";

import { TeamCapabilities, toggleCapability } from "./TeamCapabilities";
import type { TeamMember } from "./team-api";

const member: TeamMember = {
  id: "test", name: "成员", role: "", category: "", modelId: "model",
  position: "设计师", avatar: "Emma", style: "自然均衡", customStyle: "",
  skillIds: null, mcpPluginIds: null,
};

function render(selection: Partial<TeamMember>, disabled = false) {
  return renderToStaticMarkup(
    <TeamCapabilities member={{ ...member, ...selection }} disabled={disabled} onChange={() => {}} />,
  );
}

describe("成员的 Skill 和 MCP", () => {
  it("默认两项都跟随全部可用项，保存期间禁用管理操作", () => {
    const html = render({}, true);
    expect(html.match(/全部可用项/g)).toHaveLength(2);
    for (const name of ["Skill", "MCP"]) {
      expect(html).toMatch(new RegExp(`<button[^>]*aria-label="管理 ${name}"[^>]*disabled`));
    }
  });

  it("区分全部关闭与部分选择，摘要隐藏完整身份", () => {
    const html = render({ skillIds: ["user/report", "project/report"], mcpPluginIds: [] });
    expect(html).toContain("已选 2 项");
    expect(html).toContain("全部关闭");
    expect(html).not.toContain("user/");
    expect(html).not.toContain("全部可用项");
  });

  it("从全选切到自定义保留搜索结果和当前分页以外的其他完整 ID", () => {
    const available = Array.from({ length: 12 }, (_, index) => ({ id: `service-${index}` }));
    const selected = toggleCapability(null, available, "service-10", false);
    expect(selected).toHaveLength(11);
    expect(selected).toContain("service-0");
    expect(selected).toContain("service-11");
    expect(selected).not.toContain("service-10");
  });

  it("首次调整只在当前范围取值，后续跨项目增选保留之前的选择", () => {
    const local = [{ id: "user/scan" }, { id: "user/report" }];
    const first = toggleCapability(null, local, "user/scan", false);
    expect(first).toEqual(["user/report"]);
    const projectA = toggleCapability(first, [...local, { id: "project/a" }], "project/a", true);
    const projectB = toggleCapability(projectA, [...local, { id: "project/b" }], "project/b", true);
    expect(projectB).toEqual(["user/report", "project/a", "project/b"]);
  });

  it("仅取消本机同名技能，保留其他范围的项目技能。清空后重新选择不会恢复全选", () => {
    const local = [{ id: "user/report" }, { id: "user/scan" }];
    expect(toggleCapability(["user/report", "project/report"], local, "user/report", false)).toEqual(["project/report"]);
    expect(toggleCapability(["user/report"], local, "user/report", false)).toEqual([]);
    expect(toggleCapability([], local, "user/scan", true)).toEqual(["user/scan"]);
  });
});
