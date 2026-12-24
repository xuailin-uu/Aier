import { afterEach, expect, it, vi } from "vitest";

import { createSchedule, make, today } from "./model";
import { currentSource, readSchedule, selectSource, storeSchedule } from "./storage";
import { readTodayScheduleSnapshot, toggleTodayTodo } from "./today";

afterEach(() => vi.unstubAllGlobals());

it("keeps the overview on personal todos while the planner shows examples", () => {
  const saved = new Map<string, string>();
  vi.stubGlobal("localStorage", {
    getItem: (key: string) => saved.get(key) ?? null,
    setItem: (key: string, value: string) => saved.set(key, value),
  });
  const data = createSchedule();
  const task = { ...make(data.groups[0]!.id, today()), title: "整理文档" };
  storeSchedule({ ...data, items: [task] });
  storeSchedule({ ...data, items: [{ ...task, title: "演示日程" }] }, "examples");
  selectSource("examples");

  const snapshot = readTodayScheduleSnapshot();
  expect(snapshot.entries.map((entry) => entry.title)).toEqual(["整理文档"]);
  expect(toggleTodayTodo(task.id, "once").completed).toBe(1);
  expect(readSchedule("personal").data.items[0]?.done).toEqual(["once"]);
  expect(readSchedule("examples").data.items[0]?.done).toEqual([]);
  expect(currentSource()).toBe("examples");
  expect(toggleTodayTodo(task.id, "once").completed).toBe(0);
});

it("does not replace a damaged schedule with an empty calendar", () => {
  const setItem = vi.fn();
  vi.stubGlobal("localStorage", { getItem: () => "{", setItem });
  expect(readTodayScheduleSnapshot().writable).toBe(false);
  expect(toggleTodayTodo("missing", "once").writable).toBe(false);
  expect(setItem).not.toHaveBeenCalled();
});
