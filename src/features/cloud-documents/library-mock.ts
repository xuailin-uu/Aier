import type { SettingsOperationRequest, SettingsOperationKey, SettingsOperationSnapshot, SettingsOperationResult } from "../../lib/ipc/bindings";
// Isolated browser verification fixture; never imported by a production module.
import type { Channel } from "@tauri-apps/api/core";
import type { CloudDocumentActivity, CloudBatchReport, CloudBatchRequest, ChangeCloudDocumentRequest, CloudDocument, CloudListRequest, CopyCloudDocumentRequest, CreateCloudDocumentRequest, SaveCloudDocumentRequest, ImportCloudDocumentRequest, ExportCloudDocumentRequest, CloudSyncSettings, SaveCloudSyncSettingsRequest, UploadCloudDocumentsRequest, CloudUploadProgress, CloudUploadReport } from "../../lib/ipc/bindings";

type UploadFixtureEntry = Pick<CloudDocument["meta"], "name" | "kind"> & { content: string; parentIndex: number | null; encoding?: CloudDocument["meta"]["encoding"] };

export function createLibraryMock() {
  const library = { schemaVersion: 1, id: crypto.randomUUID() };
  const receipts = new Map<string, { key: SettingsOperationKey; value: SettingsOperationSnapshot }>();
  const activity: Record<string, CloudDocumentActivity> = {};
  const documents = new Map<string, CloudDocument>();
  const operations = new Map<string, CloudBatchReport>();
  let failBatchId: string | null = null;
  let failSave = false;
  let failMigration = false;
  let selectedImport: Pick<CloudDocument["meta"], "name" | "kind" | "encoding"> & { content: string } | null = null;
  let selectedUpload: UploadFixtureEntry[] | null = null;
  const exports: CloudDocument[] = [];
  let cancelExport = false;
  let syncSettings: CloudSyncSettings = { serverUrl: "https://dav.jianguoyun.com/dav/", account: "", remoteFolder: "Aier", hasPassword: false, autoSyncEnabled: false, autoSyncIntervalMinutes: 30 };
  let syncCalls = 0;
  const failure = (message: string) => ({ code: "cloud_document.fixture_error", message, requestId: "fixture", retryable: false, field: null });
  const get = (id: string) => { const value = documents.get(id); if (!value) throw failure("文档不存在"); return value; };
  const lineage = (id: string): string[] => { const parent = get(id).meta.parentId; return parent ? [...lineage(parent), parent] : []; };
  return {
    documents,
    exports,
    selectImport: (value: typeof selectedImport) => { selectedImport = value; },
    selectUpload: (value: typeof selectedUpload) => { selectedUpload = value; },
    cancelNextExport: () => { cancelExport = true; },
    syncCalls: () => syncCalls,
    failBatchItem: (id: string) => { failBatchId = id; },
    failNextSave: () => { failSave = true; },
    failMigration: () => { failMigration = true; },
    invoke(command: string, args: Record<string, unknown> = {}): unknown {
      if (command === "get_cloud_library") return { ...library };
      if (command === "resolve_cloud_view") {
        if (args.libraryId !== library.id) throw failure("文档库已切换");
        return structuredClone(get(String(args.id)));
      }
      if (command === "start_settings_operation") {
        const key = args.key as SettingsOperationKey;
        const operation = args.request as SettingsOperationRequest;
        const existing = receipts.get(key.id);
        if (existing?.key.token === key.token) return null;
        if (existing) throw failure("操作已过期");
        let result: SettingsOperationResult;
        if (operation.kind === "syncTest") {
          this.invoke("test_cloud_sync_connection", { request: operation.request });
          result = { kind: "syncTest" };
        } else if (operation.kind === "cloudSync") {
          const value = this.invoke("sync_cloud_documents") as Extract<SettingsOperationResult, { kind: "cloudSync" }>["value"];
          result = { kind: "cloudSync", value };
        } else if (operation.kind === "cloudUpload" || operation.kind === "cloudBatch") {
          if (operation.request.libraryId !== library.id) throw failure("文档库已切换");
          const { request } = operation.request;
          if (operation.kind === "cloudUpload") {
            const value = this.invoke("upload_cloud_documents", { request }) as CloudUploadReport | null;
            result = { kind: "cloudUpload", value };
          } else {
            const report = this.invoke("batch_cloud_documents", { request }) as CloudBatchReport;
            result = { kind: "cloudBatch", value: { report, action: operation.request.request.action } };
          }
        } else throw failure("不支持此操作");
        receipts.set(key.id, { key, value: { revision: 2, status: "completed", progress: null, error: null, result,
          modelIds: [], models: [], testing: [] } });
        return null;
      }
      if (command === "read_settings_operation" || command === "release_settings_operation") {
        const key = args.key as SettingsOperationKey;
        const receipt = receipts.get(key.id);
        if (!receipt || receipt.key.token !== key.token) throw failure("操作已过期");
        return command === "read_settings_operation" ? structuredClone(receipt.value)
          : receipt.value.revision === args.revision && receipts.delete(key.id);
      }
      if (command === "get_cloud_sync_settings") return structuredClone(syncSettings);
      if (command === "save_cloud_sync_settings") {
        const request = args.request as SaveCloudSyncSettingsRequest;
        if (!request.account || (!request.password && !syncSettings.hasPassword)) throw failure("请填写账号和应用密码");
        syncSettings = { serverUrl: request.serverUrl, account: request.account, remoteFolder: request.remoteFolder, hasPassword: true, autoSyncEnabled: request.autoSyncEnabled ?? false, autoSyncIntervalMinutes: request.autoSyncIntervalMinutes ?? 30 };
        return structuredClone(syncSettings);
      }
      if (command === "test_cloud_sync_connection") {
        const request = args.request as SaveCloudSyncSettingsRequest;
        if (!request.account || (!request.password && !syncSettings.hasPassword)) throw failure("请填写账号和应用密码");
        return true;
      }
      if (command === "sync_cloud_documents") { if (!syncSettings.hasPassword) throw failure("请先在设置 → 同步中保存坚果云配置"); syncCalls++; for (const { meta } of documents.values()) activity[meta.id] = { lastAccessedAt: activity[meta.id]?.lastAccessedAt ?? null, syncedRevision: meta.revision }; return { uploaded: documents.size, downloaded: 0, conflicts: 0 }; }
      if (command === "upload_cloud_documents") {
        const request = args.request as UploadCloudDocumentsRequest;
        const entries: UploadFixtureEntry[] | null = selectedUpload ?? (selectedImport ? [{ ...selectedImport, parentIndex: null }] : null);
        selectedUpload = null; selectedImport = null;
        if (!entries) return null;
        const size = (entry: typeof entries[number]) => entry.kind === "binary" ? atob(entry.content).length : new TextEncoder().encode(entry.content).length;
        const progress: CloudUploadProgress = { total: entries.length, completed: 0, uploaded: 0, failed: 0, totalBytes: entries.reduce((total, entry) => total + size(entry), 0), uploadedBytes: 0, item: null };
        const channel = args.onProgress as Channel<CloudUploadProgress> | undefined;
        const report: CloudUploadReport = { progress, items: [] };
        const send = () => channel?.onmessage?.(structuredClone(progress));
        send();
        for (const [index, entry] of entries.entries()) {
          const parentId = entry.parentIndex === null ? request.parentId : report.items[entry.parentIndex]?.document?.id;
          let document: CloudDocument["meta"] | null = null;
          let error: ReturnType<typeof failure> | null = null;
          try {
            if (parentId === undefined) throw failure("父文件夹上传失败");
            if ([...documents.values()].some(document => !document.meta.deleted && document.meta.name === entry.name && document.meta.parentId === parentId)) throw failure("目录存在同名项目");
            const created = this.invoke("create_cloud_document", { request: { parentId, name: entry.name, kind: entry.kind } }) as CloudDocument;
            created.content = entry.content;
            created.meta.encoding = entry.encoding ?? "utf8";
            created.meta.contentBytes = size(entry);
            if (["sheet", "document", "slides"].includes(entry.kind)) { const value = JSON.parse(created.content) as { id: string }; value.id = created.meta.id; created.content = JSON.stringify(value); }
            documents.set(created.meta.id, structuredClone(created));
            document = created.meta;
            progress.uploaded++; progress.uploadedBytes += size(entry);
          } catch (caught) { error = caught as ReturnType<typeof failure>; progress.failed++; }
          progress.completed++;
          const name = entry.parentIndex === null ? entry.name : `${report.items[entry.parentIndex]?.name}/${entry.name}`;
          progress.item = { index, name, bytes: size(entry), document, error };
          report.items.push(progress.item);
          send();
        }
        return structuredClone(report);
      }
      if (command === "import_cloud_document") {
        const request = args.request as ImportCloudDocumentRequest;
        const selected = request.spreadsheet ? { ...request.spreadsheet, kind: "sheet" as const, encoding: "utf8" as const } : selectedImport; selectedImport = null;
        if (!selected) return null;
        if ([...documents.values()].some(document => document.meta.name === selected.name && document.meta.parentId === request.parentId)) throw failure("目录存在同名项目");
        const document = this.invoke("create_cloud_document", { request: { name: selected.name, kind: request.asText ? "text" : selected.kind, parentId: request.parentId } }) as CloudDocument;
        document.content = selected.content; document.meta.encoding = selected.encoding ?? "utf8";
        if (["sheet", "document", "slides"].includes(document.meta.kind)) { const value = JSON.parse(document.content) as { id: string }; value.id = document.meta.id; document.content = JSON.stringify(value); }
        documents.set(document.meta.id, structuredClone(document)); return { type: "document", value: document };
      }
      if (command === "export_cloud_document") {
        if (cancelExport) { cancelExport = false; return false; }
        const request = args.request as ExportCloudDocumentRequest;
        const document = get(request.id);
        if (document.meta.revision !== request.expectedRevision) throw failure("修订冲突");
        if (exports.length >= 200) throw failure("fixture export limit");
        exports.push(structuredClone(document)); return true;
      }
      if (command === "migrate_cloud_drafts") {
        if (failMigration) throw failure("模拟旧草稿迁移失败");
        return { imported: 0, existing: 0, failures: [], nextOffset: null };
      }
      if (command === "list_quick_drafts") return [];
      if (command === "list_cloud_documents") {
        const request = args.request as CloudListRequest;
        const path = (id: string) => [...lineage(id), id].map(key => get(key).meta.name).join(" / ");
        const tree = request.expandedIds !== null && !request.search && !request.pinnedOnly && !request.deleted && !request.allDocuments;
        const ordered = [...documents.values()].map(document => document.meta).sort((a, b) => Number(b.pinned) - Number(a.pinned) || Number(b.kind === "folder") - Number(a.kind === "folder") || a.name.localeCompare(b.name));
        const flatten = (parent: string | null): typeof ordered => ordered.filter(meta => meta.parentId === parent && !meta.deleted).flatMap(meta => [meta, ...(request.expandedIds?.includes(meta.id) ? flatten(meta.id) : [])]);
        const entries = (tree ? flatten(null) : ordered).filter(meta => meta.deleted === request.deleted && !lineage(meta.id).some(id => get(id).meta.deleted) && (!request.pinnedOnly || meta.pinned) && (!request.kind || meta.kind === request.kind) && (!request.foldersOnly || meta.kind === "folder") && (tree || request.allDocuments || request.pinnedOnly || request.search || meta.parentId === request.parentId) && path(meta.id).includes(request.search));
        const size = request.foldersOnly ? 40 : 100;
        const index = entries.findIndex(meta => meta.id === request.revealId);
        const offset = index >= 0 ? Math.floor(index / size) * size : request.offset;
        const slice = entries.slice(offset, offset + size);
        return { activity: structuredClone(activity), offset, ancestors: Object.fromEntries(slice.map(meta => [meta.id, lineage(meta.id)])), paths: Object.fromEntries(slice.map(meta => [meta.id, path(meta.id)])), foldersWithChildren: slice.filter(meta => meta.kind === "folder" && [...documents.values()].some(document => document.meta.parentId === meta.id && !document.meta.deleted)).map(meta => meta.id), entries: slice, nextOffset: entries.length > offset + size ? offset + size : null };
      }
      if (command === "create_cloud_document") {
        if (documents.size >= 200) throw failure("fixture entity limit");
        const request = args.request as CreateCloudDocumentRequest;
        if (request.kind === "document" || request.kind === "slides") throw failure("已移除 Word 和演示文稿支持");
        const content = request.kind === "board" ? JSON.stringify({ type: "drawnix", version: 1, source: "web", elements: [], viewport: { zoom: 1 } }) : "";
        const document: CloudDocument = { content, waitingForSync: false, meta: { ...request, schemaVersion: 1, id: crypto.randomUUID(), revision: crypto.randomUUID(), baseRevision: null, contentHash: "fixture", contentBytes: 0, encoding: "utf8", copiedFrom: null, lastOperation: null, createdAt: "now", updatedAt: "now", deleted: false, pinned: false } };
        if (request.kind === "sheet") document.content = JSON.stringify({ id: document.meta.id, name: request.name, styles: {}, sheetOrder: ["sheet1"], sheets: { sheet1: { id: "sheet1", name: "工作表1", rowCount: 1000, columnCount: 26, cellData: {} } } });
        documents.set(document.meta.id, document); return structuredClone(document);
      }
      if (command === "batch_cloud_documents") {
        const request = args.request as CloudBatchRequest;
        const previous = operations.get(request.operationId);
        if (previous) return structuredClone(previous);
        if (operations.size >= 200) throw failure("fixture operation limit");
        const metas = [...documents.values()].map(document => document.meta).filter(meta => !meta.deleted && !lineage(meta.id).some(id => get(id).meta.deleted));
        const selected = (id: string) => [id, ...lineage(id).reverse()].map(key => request.rules.find(rule => rule.id === key)).find(rule => rule !== undefined)?.selected ?? false;
        const full = metas.filter(meta => selected(meta.id) && !metas.some(child => lineage(child.id).includes(meta.id) && !selected(child.id)));
        const targets = full.filter(meta => !lineage(meta.id).some(id => full.some(parent => parent.id === id)));
        const report: CloudBatchReport = { items: targets.map(meta => {
          const item = { id: meta.id, name: meta.name, revision: meta.revision, ancestors: lineage(meta.id) };
          try {
            if (failBatchId === meta.id) { failBatchId = null; throw failure("模拟批量项目失败"); }
            const value = request.action.type === "copy"
              ? this.invoke("copy_cloud_document", { request: { id: meta.id, expectedRevision: meta.revision, parentId: meta.parentId, copyId: crypto.randomUUID() } })
              : this.invoke("change_cloud_document", { request: { id: meta.id, expectedRevision: meta.revision, change: request.action } });
            return { ...item, resultId: (value as CloudDocument).meta.id, error: null };
          } catch (error) { return { ...item, resultId: null, error: error as ReturnType<typeof failure> }; }
        }) };
        operations.set(request.operationId, report); return structuredClone(report);
      }
      if (command === "read_cloud_document") { const id = String(args.id); const doc = get(id); activity[id] = { lastAccessedAt: new Date().toISOString(), syncedRevision: activity[id]?.syncedRevision ?? null }; return structuredClone(doc); }
      if (command === "copy_cloud_document") {
        const request = args.request as CopyCloudDocumentRequest;
        const source = get(request.id);
        const copy = { ...structuredClone(source), meta: { ...source.meta, id: request.copyId, revision: crypto.randomUUID(), name: `${source.meta.name} - 副本`, parentId: request.parentId, copiedFrom: { id: request.id, revision: request.expectedRevision } } };
        if (["sheet", "document", "slides"].includes(source.meta.kind)) { const workbook = JSON.parse(copy.content) as { id: string }; workbook.id = copy.meta.id; copy.content = JSON.stringify(workbook); }
        if (documents.has(request.copyId)) return structuredClone(get(request.copyId));
        const children = [...documents.values()].filter(document => document.meta.parentId === source.meta.id && !document.meta.deleted);
        documents.set(copy.meta.id, copy);
        for (const child of children) this.invoke("copy_cloud_document", { request: { id: child.meta.id, expectedRevision: child.meta.revision, parentId: copy.meta.id, copyId: crypto.randomUUID() } });
        return structuredClone(copy);
      }
      if (command === "save_cloud_document") {
        const request = args.request as SaveCloudDocumentRequest;
        if (failSave) { failSave = false; throw failure("模拟磁盘写入失败"); }
        const current = get(request.id);
        if (current.meta.kind === "document" || current.meta.kind === "slides" || (current.meta.kind === "binary" && !/\.csv$/i.test(current.meta.name))) throw failure("此文档类型只读，可导出原文件备份");
        if (current.meta.revision !== request.expectedRevision) throw failure("修订冲突");
        const document = { ...current, content: request.content, meta: { ...current.meta, baseRevision: current.meta.revision, revision: crypto.randomUUID() } };
        documents.set(document.meta.id, document); return structuredClone(document);
      }
      if (command === "change_cloud_document") {
        const request = args.request as ChangeCloudDocumentRequest;
        const current = structuredClone(get(request.id));
        if (current.meta.revision !== request.expectedRevision) throw failure("修订冲突");
        switch (request.change.type) {
          case "trash": current.meta.deleted = true; break;
          case "restore": current.meta.deleted = false; break;
          case "rename": current.meta.name = request.change.value; break;
          case "move": {
            const parent = request.change.value;
            if (parent === current.meta.id || (parent && lineage(parent).includes(current.meta.id))) throw failure("不能移动到自身或子目录");
            if ([...documents.values()].some(document => !document.meta.deleted && document.meta.id !== current.meta.id && document.meta.name === current.meta.name && document.meta.parentId === parent)) throw failure("目标目录存在同名项目");
            current.meta.parentId = parent; break;
          }
          case "pin": current.meta.pinned = request.change.value; break;
          case "folderColor": current.meta.folderColor = request.change.value; break;
        }
        current.meta.baseRevision = current.meta.revision; current.meta.revision = crypto.randomUUID();
        documents.set(current.meta.id, current); return structuredClone(current);
      }
      throw failure(`Unexpected fixture command: ${command}`);
    },
  };
}
