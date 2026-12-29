import type { TeamMessage, TeamMessagePage, TeamMessageQuery, TeamState_Serialize as TeamState } from "../../../lib/ipc/bindings";

export function latestTeam(previous: TeamState | undefined, next: TeamState) {
  return previous && previous.revision > next.revision ? previous : next;
}

type PageReader = (query: TeamMessageQuery) => Promise<TeamMessagePage>;

export async function recoverMessages(snapshot: TeamState, page: PageReader): Promise<TeamState> {
  const ends = snapshot.messageWatermarks;
  if (!ends) return snapshot;
  const rooms = new Map(snapshot.rooms.map(room => [room.id, room.generation]));
  const byRoom = new Map<string, TeamMessage[]>();
  const ids = new Set<string>();
  const broken = new Set<string>();
  for (const message of snapshot.messages) {
    const { roomId, generation, seq, id } = message;
    if (rooms.get(roomId) !== generation || !ends[roomId]) throw Error("群组范围已变更，请重新加载");
    const list = byRoom.get(roomId) ?? [];
    if (seq !== list.length + 1 || ids.has(id)) broken.add(roomId);
    ids.add(id);
    list.push(message);
    byRoom.set(roomId, list);
  }
  let changed = false;
  for (const [roomId, generation] of rooms) {
    const through = ends[roomId] ?? 0;
    const items = byRoom.get(roomId) ?? [];
    if (!broken.has(roomId) && items.length === through) continue;
    changed = true;
    const verified: TeamMessage[] = [];
    const known = new Set<string>();
    for (const item of items) {
      if (item.seq !== verified.length + 1 || item.seq > through || known.has(item.id)) break;
      verified.push(item);
      known.add(item.id);
    }
    while (verified.length < through) {
      const result = await page({ roomId, generation, through, after: verified.length, messageId: null });
      if (result.through !== through || result.revision < snapshot.revision || !result.messages.length) {
        throw Error("消息页已失效，请重新加载");
      }
      for (const row of result.messages) {
        if (row.roomId !== roomId || row.generation !== generation || row.seq !== verified.length + 1 ||
            row.seq > through || known.has(row.id)) throw Error("消息顺序有缺口，请重新加载");
        verified.push(row);
        known.add(row.id);
      }
      if (result.more !== (verified.length < through)) throw Error("消息页不完整，请重新加载");
    }
    byRoom.set(roomId, verified);
  }
  if (!changed) return snapshot;
  const messages = [...byRoom.values()].flat();
  if (new Set(messages.map(m => m.id)).size !== messages.length) throw Error("消息标识重复，请重新加载");
  return { ...snapshot, messages };
}
