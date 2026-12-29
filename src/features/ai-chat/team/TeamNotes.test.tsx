import { renderToStaticMarkup } from "react-dom/server";
import { describe, expect, it } from "vitest";
import { NoteContent, restoreNote, roomNotes, TeamNotes } from "./TeamNotes";
import type { TeamNote, TeamRoom, TeamState } from "./team-api";

const room: TeamRoom = {
  id: "r", name: "甲", avatar: "", about: "", memberIds: ["a"], leaderId: "a", roles: {},
  projectId: "project", showNames: false, notice: "免打扰", generation: 3, version: 1,
};
const original = {
  version: 2, sourceId: "older", text: "主页采用蓝色", tag: "重要决策", pinned: true, manual: true,
  createdAt: "2026-12-28T07:44:00Z",
};
const candidate = {
  ...original, version: 3, sourceId: "newer", text: "主页采用红色", manual: false, conflictWith: 2,
};
const note: TeamNote = {
  id: "decision", roomId: room.id, generation: room.generation, sourceId: "newer", taskId: null,
  sourceVersion: 0, history: [original, candidate], deleted: false, retiredSources: ["older", "newer"],
};

function content(item: TeamNote, pending = false) {
  return renderToStaticMarkup(<NoteContent note={item} pending={pending} save={async () => {}}
    onMessage={() => {}} onTask={() => {}} />);
}

describe("群记忆的冲突、历史与授权", () => {
  it("待决双方可追溯，显示暂停状态，不能通过恢复历史绕过选择", () => {
    const html = content(note);
    for (const text of ["两版都暂停使用", "原决定来源", "新决定来源", "版本 2", "版本 3", "蓝色", "红色",
      "保留原决定", "采用新决定"]) expect(html).toContain(text);
    expect(html).not.toContain("恢复此版本");
    expect(content(note, true).match(/disabled=""/g)).toHaveLength(2);
  });

  it.each([original, candidate])("选择 $text 使用当前乐观版本和当前来源", revision => {
    expect(restoreNote(note, revision)).toEqual({
      id: "decision", roomId: "r", generation: 3, sourceId: "newer", version: 3, delete: false,
      text: revision.text, tag: revision.tag, pinned: true,
    });
  });

  it("手工决定不借用后来一版的群消息作为来源", () => {
    const html = content({ ...note, history: [{ ...original, sourceId: null }, candidate] });
    expect(html).toContain("手动录入");
    expect(html).not.toContain("原决定来源");
    expect(html).toContain("新决定来源");
  });

  it("缺失原决定时不启用候选，也不显示无来源的选择操作", () => {
    const html = content({ ...note, history: [candidate] });
    expect(html).toContain("暂停使用");
    expect(html).not.toMatch(/采用新决定|主页采用红色/);
  });

  it("暂停时两版都能被找到。选择完成后检索只匹配生效项，历史仍可恢复", () => {
    expect(roomNotes([note], room, "蓝色", "重要决策")).toHaveLength(1);
    expect(roomNotes([note], room, "红色", "")).toHaveLength(1);
    const choice = { ...original, version: 4 };
    const resolved = { ...note, sourceId: original.sourceId, history: [...note.history, choice] };
    expect(roomNotes([resolved], room, "红色", "")).toEqual([]);
    expect(roomNotes([resolved], room, "蓝色", "")).toHaveLength(1);
    expect(content(resolved)).toContain("历史版本 · 2");
    expect(content(resolved)).toContain("恢复此版本");
    expect(restoreNote(resolved, candidate)).toMatchObject({ version: 4, sourceId: "older", text: candidate.text });
  });

  it("群、代次、删除、作废自动派生与跨群同词均不出现在检索结果", () => {
    const removed = { ...note, deleted: true };
    const summary = { ...note, id: "summary", sourceId: "older", taskId: "task",
      history: [{ ...original, manual: false, tag: "任务总结" }], retiredSources: [] };
    const stale = [removed, summary, { ...note, roomId: "other" }, { ...note, generation: 2 }];
    expect(roomNotes(stale, room, "", "")).toEqual([]);
    expect(content(removed)).toBe("");
    expect(roomNotes([summary, { ...removed, roomId: "other" }], room, "", "任务总结")).toHaveLength(1);
  });

  it.each(["项目已切换", "群已撤权"])("%s 时卸载搜索与编辑入口", change => {
    const data: TeamState = {
      revision: 1, schemaVersion: 2, messages: [], members: [], turns: [], categories: [], files: [], notes: [note],
      rooms: change === "群已撤权" ? [] : [{ ...room, projectId: "other" }],
    };
    expect(renderToStaticMarkup(<TeamNotes data={data} room={room} act={async () => {}}
      onMessage={() => {}} onTask={() => {}} pending={false} />)).toBe("");
  });

  it("未带扩展字段的旧存档保留当前来源，事实、建议和推测独立分类", () => {
    const items = ["项目事实", "建议", "推测"].map(tag => ({
      id: tag, sourceId: "previous", roomId: "r", generation: 3, taskId: null, sourceVersion: 0, deleted: false,
      history: [{ tag, version: 1, manual: true, pinned: false, text: "旧存档", createdAt: original.createdAt }],
    }));
    for (const tag of ["项目事实", "建议", "推测"]) {
      const matches = roomNotes(items, room, "旧存档", tag);
      expect(matches.map(m => m.current.tag)).toEqual([tag]);
      expect(content(matches[0]!.note)).toContain("来源 · 群消息");
    }
  });
});
