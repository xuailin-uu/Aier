// Isolated browser verification fixture; never imported by a production module.
import type { CloudBatchReport, CloudBatchRequest, ChangeCloudDocumentRequest, CloudDocument, CloudListRequest, CopyCloudDocumentRequest, CreateCloudDocumentRequest, SaveCloudDocumentRequest } from "../../lib/ipc/bindings";

export function createLibraryMock() {
  const documents = new Map<string, CloudDocument>();
  const operations = new Map<string, CloudBatchReport>();
  let failBatchId: string | null = null;
  let failSave = false;
  let failMigration = false;
  const failure = (message: string) => ({ code: "cloud_document.fixture_error", message, requestId: "fixture", retryable: false, field: null });
  const get = (id: string) => { const value = documents.get(id); if (!value) throw failure("文档不存在"); return value; };
  const lineage = (id: string): string[] => { const parent = get(id).meta.parentId; return parent ? [...lineage(parent), parent] : []; };
  return {
    documents,
    failBatchItem: (id: string) => { failBatchId = id; },
    failNextSave: () => { failSave = true; },
    failMigration: () => { failMigration = true; },
    invoke(command: string, args: Record<string, unknown> = {}): unknown {
      if (command === "migrate_cloud_drafts") {
        if (failMigration) throw failure("模拟旧草稿迁移失败");
        return { imported: 0, existing: 0, failures: [], nextOffset: null };
      }
      if (command === "list_quick_drafts") return [];
      if (command === "list_cloud_documents") {
        const request = args.request as CloudListRequest;
        const path = (id: string) => [...lineage(id), id].map(key => get(key).meta.name).join(" / ");
        const tree = request.expandedIds !== null && !request.search && !request.pinnedOnly && !request.deleted;
        const ordered = [...documents.values()].map(document => document.meta).sort((a, b) => Number(b.pinned) - Number(a.pinned) || Number(b.kind === "folder") - Number(a.kind === "folder") || a.name.localeCompare(b.name));
        const flatten = (parent: string | null): typeof ordered => ordered.filter(meta => meta.parentId === parent && !meta.deleted).flatMap(meta => [meta, ...(request.expandedIds?.includes(meta.id) ? flatten(meta.id) : [])]);
        const entries = (tree ? flatten(null) : ordered).filter(meta => meta.deleted === request.deleted && !lineage(meta.id).some(id => get(id).meta.deleted) && (!request.pinnedOnly || meta.pinned) && (!request.foldersOnly || meta.kind === "folder") && (tree || request.pinnedOnly || request.search || meta.parentId === request.parentId) && path(meta.id).includes(request.search));
        const size = request.foldersOnly ? 40 : 100;
        const index = entries.findIndex(meta => meta.id === request.revealId);
        const offset = index >= 0 ? Math.floor(index / size) * size : request.offset;
        const slice = entries.slice(offset, offset + size);
        return { offset, ancestors: Object.fromEntries(slice.map(meta => [meta.id, lineage(meta.id)])), paths: Object.fromEntries(slice.map(meta => [meta.id, path(meta.id)])), entries: slice, nextOffset: entries.length > offset + size ? offset + size : null };
      }
      if (command === "create_cloud_document") {
        if (documents.size >= 200) throw failure("fixture entity limit");
        const request = args.request as CreateCloudDocumentRequest;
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
      if (command === "read_cloud_document") return structuredClone(get(String(args.id)));
      if (command === "copy_cloud_document") {
        const request = args.request as CopyCloudDocumentRequest;
        const source = get(request.id);
        const copy = { ...structuredClone(source), meta: { ...source.meta, id: request.copyId, revision: crypto.randomUUID(), name: `${source.meta.name} - 副本`, parentId: request.parentId, copiedFrom: { id: request.id, revision: request.expectedRevision } } };
        if (source.meta.kind === "sheet") { const workbook = JSON.parse(copy.content) as { id: string }; workbook.id = copy.meta.id; copy.content = JSON.stringify(workbook); }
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
        }
        current.meta.baseRevision = current.meta.revision; current.meta.revision = crypto.randomUUID();
        documents.set(current.meta.id, current); return structuredClone(current);
      }
      throw failure(`Unexpected fixture command: ${command}`);
    },
  };
}
