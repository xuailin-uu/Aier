import { renderToStaticMarkup } from "react-dom/server";
import { describe, expect, it } from "vitest";
import { MemberProfile, Portrait, memberLabel } from "./TeamProfile";
import type { TeamMember } from "./team-api";

const member: TeamMember = {
  id: "00000002-1ed4-44ab-8107-5ab58117d4ea", name: "苏晚晴", position: " UI 设计师 ",
  avatar: "Emma", role: "  设计原型\n 保留职责全文  ", style: "耐心细致", customStyle: "先给示例",
  category: "设计", modelId: "test", skillIds: null, mcpPluginIds: [],
};

describe("成员身份", () => {
  it("优先用岗位。旧岗位留空时不泄露姓名，不把职责当成岗位", () => {
    expect(memberLabel(member)).toBe("UI 设计师");
    expect(memberLabel({ ...member, position: "  " })).toBe("未设置岗位");
  });

  it("隐藏姓名时头像的提示文字不泄漏姓名，显式选择保留相同图案", () => {
    const shown = renderToStaticMarkup(<Portrait member={member} size={29} />);
    const hidden = renderToStaticMarkup(<Portrait member={member} size={29} showName={false} />);
    expect(shown).toContain('title="苏晚晴"');
    expect(hidden).not.toContain("苏晚晴");
    expect(hidden).toContain("Emma.svg");
    expect(hidden).toContain("width:29px");
    expect(hidden).not.toContain("设计原型");
  });

  it("空头像沿用旧版按 ID 分配的图案，非法引用也不会请求外部资源", () => {
    const saved = renderToStaticMarkup(<Portrait member={{ ...member, avatar: "" }} />);
    const unknown = renderToStaticMarkup(<Portrait member={{ ...member, avatar: "https://example.org/image" }} />);
    expect(saved).toContain("Emma.svg");
    expect(unknown).toBe(saved);
    const migrated = renderToStaticMarkup(<Portrait member={{ ...member, id: "old", avatar: "" }} />);
    expect(migrated).toMatch(/<img[^>]+src="[^"]+\.svg"/);
  });

  it.each([
    { option: {}, expected: false, disabled: false },
    { option: { readOnly: true }, expected: true, disabled: false },
    { option: { readOnly: false }, expected: false, disabled: false },
    { option: { readOnly: true }, expected: true, disabled: true },
  ])("只读模式按 $option 回显，保存中为 $disabled", ({ option, expected, disabled }) => {
    const html = renderToStaticMarkup(
      <MemberProfile member={{ ...member, ...option }} onChange={() => {}} disabled={disabled} positionRequired />,
    );
    const control = html.match(/<button[^>]*aria-label="只读模式"[^>]*>/)?.[0];
    expect(control).toContain('role="switch"');
    expect(control).toContain('aria-checked="' + expected + '"');
    expect(control?.includes("disabled=")).toBe(disabled);
  });

  it.each(["自然均衡", "简短干练", "耐心细致", "严谨专业", "轻松活泼", "温和友善", "直率务实", "自定义"])(
    "回显%s并保留职责原文，只有自定义可编辑表达习惯", style => {
      const html = renderToStaticMarkup(
        <MemberProfile member={{ ...member, style }} onChange={() => {}} disabled={false} positionRequired />,
      );
      expect(html).toContain(member.role);
      expect(html).toContain('aria-label="岗位 / 身份"');
      expect(html).toMatch(new RegExp('<button[^>]*data-state="on"[^>]*>' + style + '</button>'));
      expect(html.includes("表达习惯")).toBe(style === "自定义");
      expect(html.includes("先给示例")).toBe(style === "自定义");
      expect(html.match(/aria-label="头像 \d"/g)).toHaveLength(8);
      expect(html).not.toContain("手动接单");
    },
  );
});
