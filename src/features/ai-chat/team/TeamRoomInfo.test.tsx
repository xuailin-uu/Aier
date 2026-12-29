import { renderToStaticMarkup } from "react-dom/server";
import { describe, expect, it } from "vitest";
import { MemberIdentity } from "./TeamProfile";
import { TeamRoomInfo } from "./TeamRoomInfo";
import type { TeamMember, TeamRoom, TeamState } from "./team-api";

const member: TeamMember = {
  id: "agent", name: "苏晚晴", position: "设计师", avatar: "Emma", role: "完整职责",
  category: "", style: "自然均衡", customStyle: "", modelId: "model", skillIds: null, mcpPluginIds: [],
};
const room: TeamRoom = {
  id: "room", name: "研发组", avatar: "Luna", about: "确定交付范围", memberIds: [member.id],
  leaderId: member.id, projectId: "project", roles: { agent: "只在本群生效的职责" },
  showNames: false, notice: "免打扰", version: 3, generation: 2,
};

function roomInfo(settings: Partial<TeamRoom> = {}, pending = false) {
  const current = { ...room, ...settings };
  const file: TeamState["files"][number] = {
    id: "file", roomId: room.id, generation: 2, name: "readme", relativePath: "readme",
    size: 1, mimeType: "text/plain", version: 1, source: "upload", createdAt: "", preview: "text",
    modelInput: "text", reason: null, artifact: null, sha256: "", projectId: current.projectId, sourceRevision: null,
  };
  const data: TeamState = {
    rooms: [current], members: [member], categories: [], turns: [], revision: 7, schemaVersion: 2, messages: [], notes: [],
    files: [
      file, { ...file, id: "past", generation: 1 }, { ...file, id: "other", roomId: "other-room" },
      { ...file, id: "other-project", projectId: "other-project" },
    ],
  };
  return renderToStaticMarkup(
    <TeamRoomInfo data={data} models={[]} room={current} act={async () => {}} pending={pending}
      projects={[{ id: "project", name: "旅行", projectDirectory: null, sortOrder: 0, createdAt: "", updatedAt: "" }]}
      editRoom={() => {}} editMember={() => {}} openTasks={() => {}} openFiles={() => {}}
      openNotes={() => {}} openUsage={() => {}} />,
  );
}

describe("群资料", () => {
  it("展示当前项目和当前代次的文件数量，保留显式关闭姓名设置", () => {
    const html = roomInfo();
    for (const text of ["研发组", "旅行", "确定交付范围", "文件 · 1", "群组用量", "Luna.svg"]) expect(html).toContain(text);
    expect(html).toContain('aria-checked="false"');
    expect(html).not.toContain("职责");
  });

  it("没有绑定项目时仍可显示群资料，保存期间禁用编辑", () => {
    const html = roomInfo({ projectId: null, showNames: true, about: "" }, true);
    expect(html).toContain("未关联项目");
    expect(html).toContain("暂无群介绍");
    expect(html).toContain('aria-checked="true"');
    expect(html).toMatch(/<button[^>]*aria-label="编辑群组"[^>]*disabled/);
  });

  it("关闭姓名后保留岗位与头像，同岗以序号区分", () => {
    const hidden = renderToStaticMarkup(<MemberIdentity member={member} showName={false} />);
    expect(hidden).toContain("设计师");
    expect(hidden).toContain("Emma.svg");
    expect(hidden).not.toContain("苏晚晴");
    const samePosition = renderToStaticMarkup(<MemberIdentity member={member} showName={false} label="设计师（2）" />);
    expect(samePosition).toContain("设计师（2）");
    expect(samePosition).not.toContain("苏晚晴");
    expect(renderToStaticMarkup(<MemberIdentity member={member} showName />)).toContain("苏晚晴");
    const legacy = { ...member, position: "" };
    const empty = renderToStaticMarkup(<MemberIdentity member={legacy} showName={false} />);
    expect(empty).not.toContain("苏晚晴");
    expect(empty).toContain("未设置岗位");
    expect(samePosition).not.toContain('title="苏晚晴"');
  });
});
