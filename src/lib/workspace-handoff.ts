import { commands, type SettingsOperationPosition, type ViewHandoff } from "./ipc/bindings";
import { workspaceTabPath } from "./workspace-navigation";
import { workspaceUuid } from "./workspace-settings-position";

type Pages = Map<string, Map<string, unknown>>;
type Receipt = { generation: string; token: string };
type Attempt = {
  generation: string;
  id: string;
  payload: string;
  token: string | null;
  pending: boolean;
};

// Select known fields only. Business text such as a prompt search, an editor
// body or an authentication link cannot leak through an unrelated page key.
function fields<T extends object>(page: Map<string, unknown> | undefined, defaults: T): T | null {
  if (!page || !Object.keys(defaults).some(key => page.has(key))) return null;
  return Object.fromEntries(Object.entries(defaults).map(([key, fallback]) =>
    [key, page.has(key) ? page.get(key) : fallback])) as T;
}

function collect(positions: Pages, paths: readonly string[], entries: SettingsOperationPosition[]): ViewHandoff {
  const page = (path: string) => paths.includes(workspaceTabPath(path)) ? positions.get(path) : undefined;
  function position<Key extends keyof ViewHandoff>(path: string): ViewHandoff[Key] {
    return (page(path)?.get("position") ?? null) as ViewHandoff[Key];
  }
  return {
    api: position<"api">("/api"),
    database: position<"database">("/database"),
    schedule: position<"schedule">("/schedule"),
    explorer: position<"explorer">("/files/explorer"),
    cloud: position<"cloud">("/files/drafts"),
    settings: entries.length ? { entries } : null,
    prompt: fields(page("/ai/prompt"), { view: "home", categoryId: "", tagId: "", page: 0, offset: 0, preview: null }),
    knowledge: fields(page("/ai/knowledge"), {
      baseId: null, managementPage: "documents", section: "general", page: 0, filter: "all", documents: null,
    }),
    environment: fields(page("/system/environment"), { scope: "all", pathScope: "all", showPath: false }),
    chat: fields(page("/ai/chat"), {
      conversationId: null, teamView: "projects", workspaceView: "conversation", roomId: null, scroll: null,
    }),
  };
}

function hydrate(positions: Pages, paths: readonly string[], value: ViewHandoff) {
  function restore(path: string, item: object | null, group = false) {
    if (!item || !paths.includes(workspaceTabPath(path))) return;
    positions.set(path, new Map(group ? [["position", item]] : Object.entries(item)));
  }
  restore("/api", value.api, true);
  restore("/database", value.database, true);
  restore("/schedule", value.schedule, true);
  restore("/files/explorer", value.explorer, true);
  restore("/files/drafts", value.cloud, true);
  restore("/ai/prompt", value.prompt);
  restore("/ai/knowledge", value.knowledge);
  restore("/system/environment", value.environment);
  restore("/ai/chat", value.chat);
}

function release({ generation, token }: Receipt) {
  // The host compares both values. A late cleanup cannot erase a newer save.
  void commands.releaseViewHandoff(generation, token).catch(() => undefined);
}

export function createWorkspaceHandoff(positions: Pages, changed: () => void) {
  let attempt: Attempt | null = null;
  let revision = 0;
  let activeGeneration: string | null = null;
  let loaded: Receipt | null = null;
  let operations: SettingsOperationPosition[] = [];

  function cancel() {
    if (attempt?.token) release({ generation: attempt.generation, token: attempt.token });
    attempt = null;
  }

  // undefined means the tab layout alone suffices, null requires retaining
  // this WebView. Only a matching acknowledged UUID authorizes its release.
  function prepare(paths: readonly string[], generation: string, id: string): string | null | undefined {
    if (!workspaceUuid(generation) || !id) return null;
    if (generation !== activeGeneration) {
      activeGeneration = generation;
      revision = 0;
    }
    const value = collect(positions, paths, operations);
    if (!Object.values(value).some(Boolean)) { cancel(); return; }
    let payload: string;
    try { payload = JSON.stringify(value); }
    catch { return null; }
    if (attempt?.generation === generation && attempt.id === id) {
      if (attempt.pending) return null;
      if (attempt.payload === payload) return attempt.token;
    } else {
      cancel();
    }
    const previous = attempt;
    const next: Attempt = { generation, id, payload, token: null, pending: true };
    attempt = next;
    void commands.storeViewHandoff(id, generation, ++revision, value).then(result => {
      if (result.status === "error" || !workspaceUuid(result.data)) return;
      if (attempt === next) next.token = result.data;
      else release({ generation, token: result.data });
    }).catch(() => undefined).finally(() => {
      if (!next.token && previous?.token) release({ generation, token: previous.token });
      next.pending = false;
      if (attempt === next) changed();
    });
    return null;
  }

  return {
    prepare, cancel() { cancel(); activeGeneration = null; },
    async load(generation: string, token: string, paths: readonly string[]) {
      if (!workspaceUuid(generation) || !workspaceUuid(token)) return false;
      try {
        const result = await commands.readViewHandoff(generation, token);
        if (result.status === "error") return false;
        hydrate(positions, paths, result.data);
        operations = result.data.settings?.entries ?? [];
        loaded = { generation, token };
        return true;
      } catch { return false; }
    },
    matches(generation: string, token: string) {
      return loaded?.generation === generation && loaded.token === token;
    },
    confirm() {
      if (loaded) release(loaded);
      loaded = null;
    },
    operations: () => operations,
    rememberOperation(entry: SettingsOperationPosition) {
      operations = [...operations.filter(item => item.kind !== entry.kind), entry];
      changed();
    },
    forgetOperation(entry: SettingsOperationPosition) {
      operations = operations.filter(item => item.key.id !== entry.key.id || item.key.token !== entry.key.token);
      changed();
    },
    get preparing() { return !!activeGeneration; },
  };
}
