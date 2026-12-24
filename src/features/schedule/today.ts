import { between, itemColor, progress, today, type Occ } from "./model";
import { readSchedule, storeSchedule } from "./storage";

export type TodayTodoEntry = {
  id: string;
  itemId: string;
  key: string;
  title: string;
  groupName: string;
  color: string;
  priority: number;
  timeRange: string;
  isTask: boolean;
  status: "todo" | "doing" | "done" | "overdue";
};

export type TodayScheduleSnapshot = {
  date: string;
  source: "personal";
  writable: boolean;
  total: number;
  completed: number;
  doing: number;
  overdue: number;
  entries: TodayTodoEntry[];
};

function toEntry(occ: Occ, groupName: string, color: string): TodayTodoEntry {
  const status = occ.status === 1 ? "done" : occ.doing ? "doing" : occ.status === 2 ? "overdue" : "todo";
  const timeRange = occ.slot.all ? "全天" : `${occ.slot.from}–${occ.slot.to}`;
  return {
    id: `${occ.item.id}:${occ.key}`,
    itemId: occ.item.id,
    key: occ.key,
    title: occ.item.title,
    groupName,
    color,
    priority: occ.item.priority,
    timeRange,
    isTask: occ.slot.task,
    status,
  };
}

export function readTodayScheduleSnapshot(): TodayScheduleSnapshot {
  const source = "personal";
  const { data, writable } = readSchedule(source);
  const date = today();
  const now = Date.now();
  const groupNames = new Map(data.groups.map((g) => [g.id, g.name]));
  const occs = data.items.flatMap((item) => between(item, date, date, now));

  const entries = occs
    .map((occ) => toEntry(occ, groupNames.get(occ.item.group) ?? "默认", itemColor(data, occ.item)))
    .sort((a, b) => {
      const doneRank = (s: TodayTodoEntry["status"]) => (s === "done" ? 1 : 0);
      if (doneRank(a.status) !== doneRank(b.status)) return doneRank(a.status) - doneRank(b.status);
      if (a.priority !== b.priority) return b.priority - a.priority;
      return a.timeRange.localeCompare(b.timeRange);
    });

  return {
    date,
    source,
    writable,
    total: entries.length,
    completed: entries.filter((e) => e.status === "done").length,
    doing: entries.filter((e) => e.status === "doing").length,
    overdue: entries.filter((e) => e.status === "overdue").length,
    entries,
  };
}

export function toggleTodayTodo(itemId: string, key: string): TodayScheduleSnapshot {
  const source = "personal";
  const { data, writable } = readSchedule(source);
  if (!writable) return readTodayScheduleSnapshot();
  const date = today();
  const now = Date.now();
  const target = data.items.find((item) => item.id === itemId);
  if (!target) return readTodayScheduleSnapshot();
  const occ = between(target, date, date, now).find((candidate) => candidate.key === key);
  if (!occ) return readTodayScheduleSnapshot();
  const updated = progress(occ, occ.status === 1 ? 0 : 2);
  storeSchedule({
    ...data,
    items: data.items.map((item) => (item.id === itemId ? updated : item)),
  }, source);
  return readTodayScheduleSnapshot();
}
