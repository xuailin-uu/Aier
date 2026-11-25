import { readFileSync } from "node:fs";

// Use the same Windows Node transport as the sidecar. A task is still graded
// normally if the connection drops after dispatch.
try {
  const endpoint = new URL(readFileSync(0, "utf8").trim());
  endpoint.username = "";
  endpoint.password = "";
  endpoint.search = "";
  endpoint.hash = "";
  const response = await fetch(endpoint, { method: "HEAD", redirect: "manual", signal: AbortSignal.timeout(6000) });
  process.exitCode = response.status === 429 || response.status >= 500 ? 1 : 0;
} catch {
  process.exitCode = 1;
}
