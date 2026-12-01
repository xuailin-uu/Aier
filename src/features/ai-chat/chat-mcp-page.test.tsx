import { afterEach, expect, it, vi } from "vitest";
import { useAgentPreferences } from "../../stores/agent-preferences";
import { useChatMcpPage } from "./chat-mcp-page";

const mocks = vi.hoisted(() => ({
  sync: vi.fn(async (_ids: string[], _revision: number) => ({ status: "ok", data: null })),
  effect: vi.fn<(setup: () => () => void) => void>(),
}));
vi.mock("react", async (original) => ({ ...(await original<typeof import("react")>()), useEffect: mocks.effect }));
vi.mock("../../lib/ipc/bindings", () => ({ commands: { setAiChatMcpPlugins: mocks.sync } }));

afterEach(() => {
  useAgentPreferences.setState({ mcpPluginIds: [] });
  vi.clearAllMocks();
});

it("connects on mount, coalesces remounts, applies selection changes and releases on unmount", async () => {
  useAgentPreferences.setState({ mcpPluginIds: ["one"] });
  useChatMcpPage();
  const mount = mocks.effect.mock.lastCall?.[0];
  if (!mount) throw new Error("missing page lifecycle effect");
  mount()();
  const close = mount();
  await Promise.resolve();
  useAgentPreferences.setState({ mcpPluginIds: ["one", "two"] });
  await Promise.resolve();
  close();
  useAgentPreferences.setState({ mcpPluginIds: ["three"] });
  await Promise.resolve();
  const calls = mocks.sync.mock.calls;
  expect(calls.map(([ids]) => ids)).toEqual([["one"], ["one", "two"], []]);
  const revisions = calls.map(([, revision]) => revision);
  expect(revisions).toEqual([...new Set(revisions)].sort((a, b) => a - b));
});
