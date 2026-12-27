import { useEffect } from "react";
import { toast } from "sonner";
import { commands } from "../../lib/ipc/bindings";
import { useAgentPreferences } from "../../stores/agent-preferences";
import { commandData, errorMessage } from "../local-terminal/ipc";

let revision = 0;

function syncPage(pluginIds: string[]) {
  // Order IPC even across a WebView reload. Coalesce same-tick StrictMode remounts.
  revision = Math.max(revision + 1, Math.floor((performance.timeOrigin + performance.now()) * 1000));
  const requested = revision;
  queueMicrotask(async () => {
    if (requested !== revision) return;
    try {
      await commandData(commands.setAiChatMcpPlugins(pluginIds, requested));
    } catch (error) {
      if (requested === revision) {
        toast.error(pluginIds.length ? "MCP 服务连接失败" : "MCP 服务释放失败", { description: errorMessage(error) });
      }
    }
  });
}

export function useChatMcpPage(enabled = true) {
  useEffect(() => {
    if (!enabled) return;
    syncPage(useAgentPreferences.getState().mcpPluginIds);
    const unsubscribe = useAgentPreferences.subscribe((current, previous) => {
      if (current.mcpPluginIds !== previous.mcpPluginIds) syncPage(current.mcpPluginIds);
    });
    return () => {
      unsubscribe();
      syncPage([]);
    };
  }, [enabled]);
}
