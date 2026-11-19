import { useEffect, useRef, useState } from "react";
import { Dialog } from "radix-ui";
import { LoaderCircle, X } from "lucide-react";
import { toast } from "sonner";
import { TextCodeEditor } from "../../components/editors";
import { ConfirmDialog, showSaveSuccessToast } from "../../components/ui";
import { commands, type DatabaseEngine, type MongoCollectionAction } from "../../lib/ipc/bindings";
import { databaseData, databaseError } from "./api";
import type { ObjectTarget } from "./ObjectBrowser";
import { objectLabels, objectSql } from "./object-sql";

type Props = { target: ObjectTarget; engine: DatabaseEngine; preview: boolean; execute: (sql: string) => Promise<void>; onClose: () => void; onComplete: () => void };
export function ObjectDefinitionDialog({ target, engine, preview, execute, onClose, onComplete }: Props) {
  const mongo = engine === "mongoDb";
  const label = objectLabels[target.kind];
  const [name, setName] = useState("");
  const [viewOn, setViewOn] = useState("");
  const initial = preview ? target.details[0] ?? "" : mongo ? target.kind === "functions" ? "function () {\n  return 1;\n}" : "[]" : objectSql(engine, target);
  const [sql, setSql] = useState(initial);
  const [loading, setLoading] = useState(preview && engine === "mySql" && target.kind === "functions");
  const [pending, setPending] = useState(false);
  const [discard, setDiscard] = useState(false);
  const [failed, setFailed] = useState(false);
  const alive = useRef(true);
  useEffect(() => {
    alive.current = true;
    if (preview && engine === "mySql" && target.kind === "functions") {
      void databaseData(commands.loadDatabaseObjects({ connectionId: target.connectionId, database: target.database, schema: target.schema, table: target.name, kind: "functions", offset: 0 }))
        .then((page) => { if (alive.current) setSql(page.objects[0]?.details[0] ?? ""); })
        .catch((error: unknown) => { if (alive.current) { setFailed(true); toast.error(databaseError(error)); } })
        .finally(() => { if (alive.current) setLoading(false); });
    }
    return () => { alive.current = false; };
  }, [engine, preview, target]);
  function close() {
    if (pending) return;
    if (!preview && (sql !== initial || name || viewOn)) setDiscard(true);
    else onClose();
  }
  async function save() {
    if (pending) return;
    setPending(true);
    try {
      if (mongo) {
        const action: MongoCollectionAction = target.kind === "collections" ? "create" : target.kind === "views" ? { createView: { viewOn, pipelineJson: sql } } : { createFunction: { body: sql } };
        await databaseData(commands.mutateMongoCollection({ connectionId: target.connectionId, database: target.database, collection: name.trim(), action }));
        showSaveSuccessToast(`${label}已创建`);
      } else { await execute(sql); showSaveSuccessToast(`${label}已创建`); }
      onComplete();
    } catch (error) { toast.error(databaseError(error)); }
    finally { if (alive.current) setPending(false); }
  }
  return <><Dialog.Root open onOpenChange={(open) => { if (!open) close(); }}><Dialog.Portal>
    <Dialog.Overlay className="dialog-overlay" />
    <Dialog.Content className="dialog-content database-scroll-surface database-definition-dialog" onEscapeKeyDown={(event) => { if (pending) event.preventDefault(); }} onInteractOutside={(event) => { if (pending) event.preventDefault(); }}>
      <div className="dialog-heading"><Dialog.Title>{preview ? `${label}定义预览` : `新建${label}`}</Dialog.Title><button className="icon-button" aria-label="关闭对象定义" disabled={pending} onClick={close}><X size={16} /></button></div>
      <Dialog.Description>{target.database}{target.schema ? ` / ${target.schema}` : ""}{target.name ? ` / ${target.name}` : ""}{!preview && target.kind === "functions" && engine === "mySql" ? " · 使用 RETURN 表达式，可包在 BEGIN / END 中" : ""}</Dialog.Description>
      {mongo && !preview && <div className="database-operation-dialog__fields"><label className="field-label">{label}名称<input autoFocus maxLength={120} value={name} disabled={pending} onChange={(event) => setName(event.target.value)} /></label>{target.kind === "views" && <label className="field-label">来源集合<input maxLength={120} value={viewOn} disabled={pending} onChange={(event) => setViewOn(event.target.value)} /></label>}</div>}
      {(!mongo || target.kind !== "collections") && <div className="database-definition-dialog__editor">{loading ? <LoaderCircle className="is-spinning" size={18} aria-label="正在读取函数定义" /> : failed ? <p className="database-muted">读取定义失败，请关闭后重试。</p> : <TextCodeEditor key={`${loading}:${preview}:${pending}`} readOnly={preview || pending} ariaLabel={mongo ? target.kind === "views" ? "视图聚合管道 JSON" : "函数 JavaScript 定义" : "对象 SQL 定义"} fileName={mongo ? target.kind === "views" ? "pipeline.json" : "function.js" : "definition.sql"} initialValue={sql} onChange={setSql} onSave={() => { if (!preview) void save(); }} maxLength={mongo ? 64 * 1024 : 1024 * 1024} historyDepth={8} />}</div>}
      <div className="dialog-actions"><button className="button button--secondary" disabled={pending} onClick={close}>{preview ? "关闭" : "取消"}</button>{!preview && <button className="button button--primary" disabled={pending || !sql.trim() || mongo && (!name.trim() || target.kind === "views" && !viewOn.trim())} onClick={() => { void save(); }}>{pending ? "保存中…" : "保存"}</button>}</div>
    </Dialog.Content>
  </Dialog.Portal></Dialog.Root><ConfirmDialog open={discard} title="放弃未保存修改" description={`放弃此${label}的未保存定义？`} confirmLabel="放弃修改" onOpenChange={setDiscard} onConfirm={onClose} /></>;
}
