import { create } from "zustand";
import { toast } from "sonner";

const storageKey = "developer-toolbox.database-preferences";
export const tableColors = ["blue", "cyan", "green", "amber", "rose", "purple", "gray"] as const;
export type TableColor = typeof tableColors[number];
type Preferences = { version: 1; favorites: string[]; tableColors: Record<string, TableColor> };
const empty = (): Preferences => ({ version: 1, favorites: [], tableColors: {} });
export const databasePreferenceKey = (connectionId: string, database: string, schema: string | null = null, table: string | null = null) => JSON.stringify([connectionId, database, schema, table]);

function validKey(key: string, table: boolean) {
  if (key.length > 2000) return false;
  try {
    const value: unknown = JSON.parse(key);
    const name = (part: unknown) => typeof part === "string" && part.length > 0 && part.length <= 128 && !/[\u0000-\u001f\u007f]/u.test(part);
    return Array.isArray(value) && value.length === 4 && typeof value[0] === "string" && /^[0-9a-f]{8}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{12}$/iu.test(value[0]) && name(value[1])
      && (table ? (value[2] === null || name(value[2])) && name(value[3]) : value[2] === null && value[3] === null)
      && key === JSON.stringify(value);
  } catch { return false; }
}

export function parseDatabasePreferences(value: unknown): Preferences {
  if (!value || typeof value !== "object" || Array.isArray(value)) return empty();
  const data = value as Record<string, unknown>;
  if (data.version !== 1 || Object.keys(data).some((key) => !["version", "favorites", "tableColors"].includes(key))
    || !Array.isArray(data.favorites) || data.favorites.length > 512 || !data.favorites.every((key): key is string => typeof key === "string" && validKey(key, false))
    || new Set(data.favorites).size !== data.favorites.length || !data.tableColors || typeof data.tableColors !== "object" || Array.isArray(data.tableColors)) return empty();
  const colors = Object.entries(data.tableColors);
  if (colors.length > 1024 || colors.some(([key, color]) => !validKey(key, true) || !tableColors.includes(color as TableColor))) return empty();
  return { version: 1, favorites: [...data.favorites], tableColors: Object.fromEntries(colors) as Record<string, TableColor> };
}

function readPreferences() {
  try {
    const raw = localStorage.getItem(storageKey);
    return parseDatabasePreferences(raw && raw.length <= 512 * 1024 ? JSON.parse(raw) as unknown : null);
  } catch { return empty(); }
}
export const useDatabasePreferences = create<Preferences & {
  toggleFavorite: (key: string) => void;
  setTableColor: (key: string, color: TableColor | null) => void;
}>((set, get) => {
  const save = (preferences: Preferences) => {
    const serialized = JSON.stringify(preferences);
    if (serialized.length > 512 * 1024) { toast.warning("数据库显示偏好已达到容量上限"); return; }
    try { localStorage.setItem(storageKey, serialized); }
    catch { toast.warning("数据库显示偏好暂未保存", { description: "本次操作仍有效，重启后可能恢复。" }); }
    set(preferences);
  };
  return {
    ...readPreferences(),
    toggleFavorite: (key) => {
      if (!validKey(key, false)) return;
      const current = get();
      const removing = current.favorites.includes(key);
      if (!removing && current.favorites.length >= 512) { toast.warning("最多收藏 512 个数据库"); return; }
      save({ version: 1, favorites: removing ? current.favorites.filter((value) => value !== key) : [...current.favorites, key], tableColors: current.tableColors });
    },
    setTableColor: (key, color) => {
      if (!validKey(key, true) || color !== null && !tableColors.includes(color)) return;
      const current = get();
      if (color !== null && !current.tableColors[key] && Object.keys(current.tableColors).length >= 1024) { toast.warning("最多设置 1024 张表的颜色"); return; }
      const colors = { ...current.tableColors };
      if (color === null) delete colors[key]; else colors[key] = color;
      save({ version: 1, favorites: current.favorites, tableColors: colors });
    },
  };
});
