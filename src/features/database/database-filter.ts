import type { DatabaseConnectionConfig } from "../../lib/ipc/bindings";

type DisplayScope = Pick<DatabaseConnectionConfig, "engine" | "visibleDatabases" | "databaseFilterEnabled">;
const legacyHiddenDatabases = new Set(["information_schema", "performance_schema", "mysql", "sys"]);

export function filterConnectionDatabases(config: DisplayScope, names: readonly string[]): string[] {
  if (config.databaseFilterEnabled === false) return [...names];
  if (config.databaseFilterEnabled === true || config.visibleDatabases.length > 0) {
    const selected = new Set(config.visibleDatabases);
    return names.filter((name) => selected.has(name));
  }
  // Legacy configurations had no explicit all/none choice. Preserve their scope.
  return config.engine === "mySql" ? names.filter((name) => !legacyHiddenDatabases.has(name)) : [...names];
}
