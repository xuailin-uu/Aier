import { useQuery } from "@tanstack/react-query";
import { isTauri } from "@tauri-apps/api/core";
import { commands } from "../../lib/ipc/bindings";
import { collectionData } from "./api";
export const GLOBAL_ENVIRONMENT = "00000000-0000-4000-8000-000000000001";
export const environmentKey = ["api-collection-environments"] as const;
export function useCollectionEnvironments() {
  return useQuery({ queryKey: environmentKey, queryFn: () => collectionData(commands.listApiCollectionEnvironments()), enabled: isTauri(), retry: false, staleTime: 30_000 });
}
