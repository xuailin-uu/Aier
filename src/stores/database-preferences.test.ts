import { afterEach, describe, expect, it, vi } from "vitest";
import { databasePreferenceKey, parseDatabasePreferences, useDatabasePreferences } from "./database-preferences";

const id = "d0a013c5-dd7d-4967-8c17-645bf28b759a";
const database = databasePreferenceKey(id, "fixture");
const table = databasePreferenceKey(id, "fixture", "public", "items");
afterEach(() => { vi.unstubAllGlobals(); useDatabasePreferences.setState({ favorites: [], tableColors: {} }); });

describe("数据库收藏与表颜色偏好", () => {
  it("validates version, target identities, preset colors, duplicates and hard limits", () => {
    const valid = { version: 1, favorites: [database], tableColors: { [table]: "blue" } };
    expect(parseDatabasePreferences(valid)).toEqual(valid);
    for (const value of [null, { ...valid, version: 2 }, { ...valid, extra: true }, { ...valid, favorites: [database, database] },
      { ...valid, favorites: [table] }, { ...valid, favorites: ["__proto__"] }, { ...valid, tableColors: { [database]: "blue" } },
      { ...valid, tableColors: { [table]: "url(unsafe)" } }, { ...valid, favorites: Array(513).fill(database) },
      { ...valid, tableColors: Object.fromEntries(Array.from({ length: 1025 }, (_, index) => [databasePreferenceKey(id, "fixture", null, String(index)), "blue"])) }]) {
      expect(parseDatabasePreferences(value)).toEqual({ version: 1, favorites: [], tableColors: {} });
    }
  });
  it("reads cyan alongside legacy colors without discarding favorites or table preferences", () => {
    const colors = Object.fromEntries(["cyan", "amber", "gray"].map(color => [databasePreferenceKey(id, "fixture", null, color), color]));
    const stored = { version: 1, favorites: [database], tableColors: colors };
    expect(parseDatabasePreferences(stored)).toEqual(stored);
    const setItem = vi.fn(); vi.stubGlobal("localStorage", { setItem });
    useDatabasePreferences.getState().setTableColor(table, "cyan");
    expect(JSON.parse(setItem.mock.lastCall?.[1] as string).tableColors).toEqual({ [table]: "cyan" });
  });
  it("persists toggles and color reset without changing another schema or database", () => {
    const setItem = vi.fn(); vi.stubGlobal("localStorage", { setItem });
    const other = databasePreferenceKey(id, "fixture", "other", "items");
    useDatabasePreferences.getState().toggleFavorite(database);
    useDatabasePreferences.getState().setTableColor(table, "blue");
    useDatabasePreferences.getState().setTableColor(other, "rose");
    expect(useDatabasePreferences.getState().favorites).toEqual([database]);
    useDatabasePreferences.getState().toggleFavorite(database);
    useDatabasePreferences.getState().setTableColor(table, null);
    expect(useDatabasePreferences.getState().tableColors).toEqual({ [other]: "rose" });
    expect(JSON.parse(setItem.mock.lastCall?.[1] as string)).toEqual({ version: 1, favorites: [], tableColors: { [other]: "rose" } });
  });
  it("keeps names containing punctuation distinct from schema-qualified names", () => {
    expect(databasePreferenceKey(id, "fixture", null, "public.items")).not.toBe(table);
    expect(databasePreferenceKey(id, "other", "public", "items")).not.toBe(table);
  });
});
