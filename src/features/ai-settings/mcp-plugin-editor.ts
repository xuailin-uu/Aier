import type {
  McpPluginDetail,
  McpPluginTestStatus,
} from "../../lib/ipc/bindings";

type PluginCredentialState = Pick<McpPluginDetail, "fields" | "secretPreviews">;

export function pluginUpdateValues(
  plugin: PluginCredentialState,
  values: Readonly<Record<string, string>>,
) {
  const fields = new Map(plugin.fields.map((field) => [field.id, field]));
  return Object.fromEntries(
    Object.entries(values).filter(([fieldId, value]) => {
      const field = fields.get(fieldId);
      if (!field?.secret) return true;
      const replacement = value.trim();
      return replacement.length > 0 && replacement !== plugin.secretPreviews[fieldId];
    }),
  );
}

export function pluginTestTone(
  status: McpPluginTestStatus,
  latencyMs: number | null,
): "healthy" | "warning" | "failed" | "untested" {
  if (status === "untested") return "untested";
  if (status !== "healthy") return "failed";
  return latencyMs !== null && latencyMs > 1_000 ? "warning" : "healthy";
}
