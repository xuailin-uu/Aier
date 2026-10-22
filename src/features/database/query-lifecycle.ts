import type { DatabaseSessionView } from "../../lib/ipc/bindings";
import { databaseErrorCode } from "./api";

type SessionHandle = { sessionId: string | null; opened: Promise<DatabaseSessionView> | null };

export function isClosedQuerySession(error: unknown): boolean {
  return databaseErrorCode(error) === "database.stale_session";
}

export function saveOutcomeIsUncertain(error: unknown): boolean {
  const code = databaseErrorCode(error);
  return code === null || ["database.execution_unknown", "database.timeout", "database.connection_failed"].includes(code);
}

// A settled open promise must never resurrect a session that a terminal frame closed.
// Failed release keeps ownership so a subsequent close can finish the cleanup.
export async function releaseQuerySession(handle: SessionHandle, release: (id: string) => Promise<unknown>): Promise<void> {
  try {
    const id = handle.sessionId ?? (await handle.opened)?.id;
    if (id) { handle.sessionId = id; await release(id); }
    handle.sessionId = null;
    handle.opened = null;
  } catch (error) {
    handle.opened = null;
    if (!isClosedQuerySession(error)) throw error;
    handle.sessionId = null;
  }
}

export function queryRejectedBeforeExecution(error: unknown): boolean {
  return ["database.busy", "database.invalid_input", "database.limit_exceeded", "database.conflict", "database.schema_changed", "database.permission_denied", "database.unsupported_operation"].includes(databaseErrorCode(error) ?? "");
}

export async function closeQueryHandle(handle: SessionHandle & { stopping: boolean; cancelRequested: boolean }, release: (id: string) => Promise<unknown>): Promise<void> {
  handle.stopping = true;
  handle.cancelRequested = true;
  try { await releaseQuerySession(handle, release); }
  finally { handle.stopping = false; handle.cancelRequested = false; }
}
