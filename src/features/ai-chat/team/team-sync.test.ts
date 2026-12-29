import { describe, expect, it, vi } from "vitest";

import type { TeamMessage, TeamRoom, TeamState } from "./team-api";
import { latestTeam, recoverMessages } from "./team-sync";

const room: TeamRoom = {
  id: "room", name: "设计组", roles: {}, about: "", memberIds: ["product"], avatar: "", leaderId: "product",
  projectId: "demo", showNames: true, notice: "全部", generation: 2, version: 3,
};
function row(seq: number): TeamMessage {
  return {
    id: "msg-" + seq, roomId: room.id, generation: 2, seq, turnId: "source-" + seq, runId: null, author: null,
    body: "第一版", createdAt: "", quoteId: null, quoteFileId: null, mentions: [], fileIds: [], receipts: [],
    taskIds: [], targetIds: [], unread: false, legacy: false,
  };
}
function snapshot(messages: TeamMessage[], through = 5): TeamState {
  return {
    rooms: [room], members: [], categories: [], turns: [], revision: 21, messages, files: [], schemaVersion: 2,
    notes: [], messageWatermarks: { room: through },
  };
}

describe("群消息按同一水位重连", () => {
  it("乱序、漏页和重复事件仅补取缺口，旧修订不会再覆盖已读", async () => {
    const start = snapshot([row(1),row(2),row(2),row(5),row(4)]);
    const page = vi.fn().mockResolvedValueOnce({ revision: 21, through: 5, more: true, messages: [row(3),row(4)] })
      .mockResolvedValueOnce({ revision: 22, through: 5, more: false, messages: [row(5)] });
    const result = await recoverMessages(start, page);
    expect(result.messages.map(m=>m.seq)).toEqual([1,2,3,4,5]);
    expect(page.mock.calls.map(([request])=>request)).toEqual([2,4].map(after => ({
      roomId: room.id, generation: 2, after, through: 5, messageId: null,
    })));
    const newest = { ...result, revision: 23 };
    expect(latestTeam(newest, result)).toBe(newest);
    expect(await recoverMessages(newest, page)).toBe(newest);
    expect(page).toHaveBeenCalledTimes(2);
  });

  it("尾页完全丢失仍按群和代次取回，禁止混入下一代", async () => {
    const start = snapshot([row(1)],2);
    const page = { revision: 23, through: 2, more: false, messages: [row(2)] };
    expect((await recoverMessages(start, async()=>page)).messages).toEqual([row(1),row(2)]);
    for (const invalid of [
      { ...page, messages: [{...row(2), generation: 3}] },
      { ...page, messages: [{...row(2), roomId: "other"}] },
      { ...page, revision: 19 }, { ...page, through: 3 }, { ...page, messages: [] },
      { ...page, more: true }, { ...page, messages: [row(3)] }, { ...page, messages: [row(1)] },
    ]) await expect(recoverMessages(start, async()=>invalid)).rejects.toThrow();
  });

  it("两群相同序号独立并按稳定 ID 合并", async () => {
    const state = snapshot([row(1),{...row(1),id:"other-1",roomId:"other"}],1);
    state.rooms.push({...room,id:"other"});
    state.messageWatermarks = { room: 1, other: 2 };
    const page = vi.fn().mockResolvedValueOnce({revision:21,through:2,more:false,
      messages: [{...row(2),id:"other-2",roomId:"other"}]});
    const result = await recoverMessages(state,page);
    expect(result.messages.map(m=>m.id)).toEqual(["msg-1","other-1","other-2"]);
    expect(page).toHaveBeenCalledOnce();
    expect(page.mock.calls[0]![0].roomId).toBe("other");
  });
});
