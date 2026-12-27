import { useWindowVisibility, useWorkspaceVisible } from "../../lib/workspace-resources";

export function useTerminalVisibility() {
  const paneVisible = useWorkspaceVisible();
  const windowVisible = useWindowVisibility();
  return paneVisible && windowVisible;
}
