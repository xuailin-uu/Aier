import { lazy, Suspense, useCallback, useRef, useState } from "react";
import { useQuery } from "@tanstack/react-query";
import { ArrowLeft, History, RefreshCw } from "lucide-react";
import { commands, type CloudMigrationFailure, type CloudMigrationReport } from "../../lib/ipc/bindings";
import { cloudData, cloudErrorMessage } from "./ipc";
import { CloudDocumentPage } from "./CloudDocumentPage";
import { useWorkspaceProtection } from "../../components/shell/WorkspaceProtection";

const LegacyDrafts = lazy(() => import("../quick-drafts").then((module) => ({ default: module.QuickDraftPage })));

export function CloudDocumentsEntry() {
  const [legacy, setLegacy] = useState(false);
  const protection = useWorkspaceProtection();
  const legacyFlush = useRef<(() => Promise<void>) | null>(null);
  const registerLegacyFlush = useCallback((flush: (() => Promise<void>) | null) => { legacyFlush.current = flush; }, []);
  const migration = useQuery({
    queryKey: ["cloud-document-migration"], gcTime: 0, retry: false, refetchOnWindowFocus: false,
    queryFn: async ({ signal }) => {
      let offset: number | null = 0;
      const failures: CloudMigrationFailure[] = [];
      let imported = 0, existing = 0, failureCount = 0;
      while (offset !== null && !signal.aborted) {
        const result: CloudMigrationReport = await cloudData(commands.migrateCloudDrafts(offset));
        imported += result.imported; existing += result.existing; failureCount += result.failures.length;
        // Bound the displayed report; the legacy source retains every failed item.
        failures.push(...result.failures.slice(0, Math.max(0, 100 - failures.length)));
        offset = result.nextOffset;
      }
      if (signal.aborted) throw new Error("迁移已中止，已完成的文档保留，可重试继续");
      return { imported, existing, failures, failureCount };
    },
  });
  if (legacy) return <div className="cloud-documents-entry"><div className="cloud-documents-entry__notice"><button className="button button--secondary" onClick={() => void legacyFlush.current?.().then(() => { setLegacy(false); void migration.refetch(); }).catch(() => undefined)}><ArrowLeft size={14} />返回云文档</button><span>旧草稿恢复入口；此处修改不会覆盖已迁移文档</span></div><Suspense fallback={<p>正在恢复旧草稿…</p>}><LegacyDrafts registerFlush={registerLegacyFlush} /></Suspense></div>;
  return <div className="cloud-documents-entry">
    {(migration.isPending || migration.isError || Boolean(migration.data?.failureCount)) && <div className="cloud-documents-entry__notice" role="status">
      <span>{migration.isPending ? "正在迁移旧草稿恢复内容…" : migration.isError ? cloudErrorMessage(migration.error) : `${migration.data?.failureCount} 个草稿未能迁移，原记录仍保留。${migration.data?.failures[0]?.message ?? ""}`}</span>
      {!migration.isPending && <button className="icon-button" aria-label="重试旧草稿迁移" title="重试旧草稿迁移" onClick={() => void protection.request(["/files/drafts"], async () => { await migration.refetch(); })}><RefreshCw size={15} /></button>}
      <button className="button button--secondary" disabled={migration.isPending} onClick={() => void protection.request(["/files/drafts"], () => setLegacy(true))}><History size={15} />打开旧草稿</button>
    </div>}
    {!migration.isPending && <CloudDocumentPage />}
  </div>;
}
