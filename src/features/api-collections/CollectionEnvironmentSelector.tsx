import { useMemo, type ReactNode } from "react";
import { Select, SelectContent, SelectItem, SelectTrigger, SelectValue } from "../../components/ui";
import type { CollectionEnvironmentCatalog } from "../../lib/ipc/bindings";
import { CollectionVariablesContext } from "./CollectionVariableEditor";
import type { VariableSuggestion } from "./variable-completion";
import { GLOBAL_ENVIRONMENT } from "./environment-api";
export function collectionSuggestions(catalog: CollectionEnvironmentCatalog | undefined, selected: string | null): VariableSuggestion[] {
  if (!catalog) return [];
  const environment = catalog.sets.find(set => set.id === selected && set.active);
  const variables = new Map<string, VariableSuggestion>();
  if (environment) {
    const global = catalog.sets.find(set => set.id === GLOBAL_ENVIRONMENT);
    for (const set of [global, environment]) for (const row of set?.variables ?? []) if (row.enabled) variables.set(row.key, { name: row.key, example: row.value, description: `来自“${set!.name}”的环境变量`, secret: row.secret, source: set!.name });
  }
  return [...variables.values(), ...catalog.presets.map(item => ({ ...item, secret: false, source: "预设变量" }))];
}
export function CollectionEnvironmentScope({ catalog, selected, children }: { catalog: CollectionEnvironmentCatalog | undefined; selected: string | null; children: ReactNode }) {
  const suggestions = useMemo(() => collectionSuggestions(catalog, selected), [catalog, selected]);
  return <CollectionVariablesContext.Provider value={suggestions}>{children}</CollectionVariablesContext.Provider>;
}
export function CollectionEnvironmentSelector({ catalog, selected, disabled, onChange }: { catalog: CollectionEnvironmentCatalog | undefined; selected: string | null; disabled: boolean; onChange: (id: string | null) => void }) {
  const missing = !!selected && !catalog?.sets.some(set => set.id === selected && set.active);
  return <label className="collection-environment-selector"><span>环境变量集合</span><Select value={selected ?? "none"} disabled={disabled || !catalog} onValueChange={id => onChange(id === "none" ? null : id)}><SelectTrigger aria-label="环境变量集合"><SelectValue /></SelectTrigger><SelectContent><SelectItem value="none">不设环境</SelectItem>{missing && <SelectItem value={selected!} disabled>集合已删除或未激活</SelectItem>}{catalog?.sets.filter(set => set.active).map(set => <SelectItem key={set.id} value={set.id}>{set.name}</SelectItem>)}</SelectContent></Select></label>;
}
