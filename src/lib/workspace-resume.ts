import {
  normalizeWorkspaceSplitRatio, useWorkspaceTabsStore, type WorkspaceLayout, type WorkspacePane, type WorkspaceSplit,
} from "../stores/workspace-tabs-store";
import {
  defaultHomePath, isSettingsPath, isSystemPath, systemWorkspacePath,
  workspaceEmptyPath, workspaceNavigationItem, workspaceTabPath,
} from "./workspace-navigation";

import { readDeveloperEntry } from "./developer-entry";
import { objectWithOnly, settingsPositionRules, workspaceUuid } from "./workspace-settings-position";

const key = "toolbox:workspace-resume-v2";
const legacyKey = "toolbox:workspace-resume-v1";
export type UpdateDocument = { libraryId: string; id: string; revision: string; waitingForSync: boolean };
type Snapshot = WorkspaceLayout & {
  updateDocument?: UpdateDocument;
  path: string;
  version: 2;
  generation: string | null;
  position?: Record<string, unknown>;
  handoff?: string;
};
type Stored = { key: string; raw: string; snapshot: Snapshot };

// A finite allowlist of routes and layout metadata bounds the record without
// truncating a user's tabs or persisting page values, text, URLs or parameters.
function validate(value: unknown, legacy: boolean): Snapshot | null {
  const fields = ["path", "tabPaths", "split"];
  if (!legacy) fields.push("version", "generation", "lastWorkPath", "systemPath", "focusedPane", "position", "handoff", "updateDocument");
  if (!objectWithOnly(value, fields) || (!legacy && value.version !== 2)) return null;
  const { path, tabPaths, split } = value;
  if (typeof path !== "string" || !Array.isArray(tabPaths) ||
    !tabPaths.every((tab): tab is string => typeof tab === "string" && !!workspaceNavigationItem(tab)) ||
    new Set(tabPaths).size !== tabPaths.length) return null;

  const generation = legacy ? null : value.generation;
  if (generation !== null && !workspaceUuid(generation)) return null;
  const lastWorkPath = legacy ? path : value.lastWorkPath;
  const systemPath = legacy ? (isSystemPath(path) ? path : systemWorkspacePath) : value.systemPath;
  const focusedPane = legacy ? "primary" : value.focusedPane;
  if (typeof lastWorkPath !== "string" || (path !== lastWorkPath && !isSettingsPath(path)) ||
    typeof systemPath !== "string" || !isSystemPath(systemPath) ||
    (focusedPane !== "primary" && focusedPane !== "split")) return null;
  const primary = workspaceTabPath(lastWorkPath);
  if (primary !== workspaceEmptyPath && !tabPaths.includes(primary)) return null;
  if (primary === systemWorkspacePath && lastWorkPath !== systemPath) return null;
  if (systemPath !== systemWorkspacePath && !tabPaths.includes(systemWorkspacePath)) return null;

  let secondary: WorkspaceSplit | null = null;
  if (split !== null) {
    if (!objectWithOnly(split, ["path", "direction", "ratio"])) return null;
    const { path: tab, direction, ratio } = split;
    if (typeof tab !== "string" || !tabPaths.includes(tab) || tab === primary ||
      (direction !== "right" && direction !== "down") || typeof ratio !== "number" ||
      normalizeWorkspaceSplitRatio(ratio) !== ratio) return null;
    secondary = { path: tab, direction, ratio };
  } else if (focusedPane === "split") return null;
  if (primary === workspaceEmptyPath && tabPaths.length !== (secondary ? 1 : 0)) return null;
  const snapshot: Snapshot = { version: 2, generation, path, tabPaths, split: secondary, systemPath, lastWorkPath, focusedPane };
  if (value.updateDocument !== undefined) {
    const doc = value.updateDocument;
    if (generation || !tabPaths.includes("/files/drafts") ||
        !objectWithOnly(doc, ["libraryId", "id", "revision", "waitingForSync"]) ||
        !workspaceUuid(doc.libraryId) || !workspaceUuid(doc.id) || !workspaceUuid(doc.revision) ||
        typeof doc.waitingForSync !== "boolean") return null;
    snapshot.updateDocument = { libraryId: doc.libraryId, id: doc.id, revision: doc.revision, waitingForSync: doc.waitingForSync };
  }
  if (value.handoff !== undefined) {
    if (!generation || !workspaceUuid(value.handoff)) return null;
    snapshot.handoff = value.handoff;
  }
  if (value.position !== undefined) {
    const rules = isSettingsPath(path) && settingsPositionRules(path);
    if (!rules || !objectWithOnly(value.position, Object.keys(rules))) return null;
    for (const [field, entry] of Object.entries(value.position)) {
      if (!rules[field]?.(entry)) return null;
    }
    snapshot.position = value.position;
  }
  return snapshot;
}

function decode(raw: string, legacy: boolean) {
  try { return validate(JSON.parse(raw), legacy); }
  catch { return null; }
}

export function getStoredHandoff(generation: string) {
  try {
    const raw = localStorage.getItem(key);
    const data = raw ? decode(raw, false) : null;
    return data?.generation === generation && data.handoff
      ? { token: data.handoff, paths: data.tabPaths } : null;
  } catch { return null; }
}

function removeMatching(record: Stored) {
  try {
    if (localStorage.getItem(record.key) !== record.raw) return false;
    localStorage.removeItem(record.key);
    return true;
  } catch { return false; }
}

export function createResumeTransaction(
  committed: (path: string, pane: WorkspacePane | "settings") => boolean,
  positions = new Map<string, Map<string, unknown>>(),
) {
  let prepared: Stored | null = null;
  let restoring: Stored | null = null;

  function prepare(path: string, generation?: string, handoff?: string, updateDocument?: UpdateDocument) {
    if (restoring) return false;
    const state = useWorkspaceTabsStore.getState();
    const lastWorkPath = isSettingsPath(path) ? state.lastWorkPath : path;
    const rules = isSettingsPath(path) && settingsPositionRules(path);
    const page = positions.get(path);
    const position = rules && page
      ? Object.fromEntries([...page].filter(([field]) => Object.hasOwn(rules, field)))
      : undefined;
    const snapshot = validate({
      version: 2, generation: generation ?? null, path, lastWorkPath, position, handoff, updateDocument,
      tabPaths: state.tabPaths, split: state.split, focusedPane: state.focusedPane,
      systemPath: isSystemPath(lastWorkPath) ? lastWorkPath : state.systemPath,
    }, false);
    if (!snapshot) return false;
    try {
      const raw = JSON.stringify(snapshot);
      localStorage.setItem(key, raw);
      const read = localStorage.getItem(key);
      if (read !== raw || !decode(read, false)) return false;
      prepared = { key, raw, snapshot };
      return true;
    } catch { return false; }
  }

  function restore(generation?: string, loaded?: (generation: string, token: string) => boolean) {
    try {
      const current = localStorage.getItem(key);
      const legacy = current == null && generation === undefined;
      const name = legacy ? legacyKey : key;
      const raw = legacy ? localStorage.getItem(legacyKey) : current;
      if (!raw) return defaultHomePath;
      const snapshot = decode(raw, legacy);
      if (!snapshot) {
        if (localStorage.getItem(name) === raw) localStorage.removeItem(name);
        return defaultHomePath;
      }
      if (snapshot.generation !== (generation ?? null)) return defaultHomePath;
      if (snapshot.handoff && (!generation || !loaded?.(generation, snapshot.handoff))) return defaultHomePath;
      if (snapshot.path === "/settings/developer" && readDeveloperEntry() === "locked") {
        snapshot.path = "/settings/about";
        delete snapshot.position;
      }
      const { path, lastWorkPath, tabPaths, split, systemPath, focusedPane } = snapshot;
      restoring = { key: name, raw, snapshot };
      if (snapshot.updateDocument) {
        positions.set("/files/drafts", new Map([["updateDocument", snapshot.updateDocument]]));
      }
      if (snapshot.position) positions.set(path, new Map(Object.entries(snapshot.position)));
      useWorkspaceTabsStore.setState({ lastWorkPath, tabPaths, split, systemPath, focusedPane });
      return path;
    } catch { return defaultHomePath; }
  }

  function ready() {
    if (!restoring) return true;
    const { path, split, systemPath } = restoring.snapshot;
    if (isSettingsPath(path)) return committed(path, "settings");
    return committed(path, "primary") &&
      (!split || committed(split.path === systemWorkspacePath ? systemPath : split.path, "split"));
  }

  return {
    prepare, restore, ready,
    generation: () => restoring?.snapshot.generation ?? null,
    confirm() {
      if (!restoring) return true;
      if (!ready() || !removeMatching(restoring)) return false;
      restoring = null;
      return true;
    },
    cancel() {
      if (prepared) removeMatching(prepared);
      prepared = null;
    },
  };
}
