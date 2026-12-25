import { createRoot } from "react-dom/client";
import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import { mockIPC } from "@tauri-apps/api/mocks";
import { useApplyTheme } from "../../../src/components/shell/AppShell";
import { useUiStore } from "../../../src/stores/ui-store";
import * as Tabs from "../../../src/components/ui/ResponsiveTabs";
import { NetworkPage } from "../../../src/features/network/NetworkPage";
import "../../../src/styles/tokens.css";
import "../../../src/styles/app.css";

// Exercise the production header without probing the host or contacting speed-test sites.
mockIPC(command => {
  if (command === "list_network_speed_sites" || command === "list_network_latency_sites") return [];
  throw new Error("测量页签时不访问系统网络");
});
function ThemedNetwork() {
  useApplyTheme();
  return <NetworkPage />;
}
Object.assign(window, { setTheme: useUiStore.getState().setTheme });
createRoot(document.getElementById("network")!).render(
  <QueryClientProvider client={new QueryClient()}><ThemedNetwork /></QueryClientProvider>,
);

// Known fractional widths expose mixing rounded clientWidth with DOMRect measurements.
createRoot(document.getElementById("probe")!).render(
  <Tabs.Root defaultValue="second" style={{ display: "flex", width: "100%", minWidth: 0 }}>
    <Tabs.List aria-label="尺寸边界">
      <Tabs.Trigger value="first" style={{ width: 80.125 }}>首页</Tabs.Trigger>
      <Tabs.Trigger value="second" style={{ width: 80.125 }}>当前</Tabs.Trigger>
      <Tabs.Trigger value="third" disabled style={{ width: 80 }}>禁用</Tabs.Trigger>
    </Tabs.List>
  </Tabs.Root>,
);

createRoot(document.getElementById("many")!).render(
  <Tabs.Root defaultValue="1">
    <Tabs.List aria-label="固定选项">
      {Array.from({ length: 9 }, (_, index) =>
        <Tabs.Trigger key={index} value={String(index)}>{index}</Tabs.Trigger>)}
    </Tabs.List>
  </Tabs.Root>,
);
