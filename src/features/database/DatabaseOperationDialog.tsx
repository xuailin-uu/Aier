import { DialogCloseButton } from "../../components/ui/DialogCloseButton";
import { useDatabaseNotice } from "./use-database-notice";
import { useCallback, useEffect, useRef, useState } from "react";
import { Dialog } from "radix-ui";
import { LoaderCircle } from "lucide-react";

import { Select, SelectContent, SelectItem, SelectTrigger, SelectValue, showSaveSuccessToast } from "../../components/ui";
import { commands, type DatabaseOperation, type DatabaseOperationOptions, type DatabaseOperationPreview, type LoadDatabaseOperationOptionsRequest } from "../../lib/ipc/bindings";
import { databaseData, databaseError } from "./api";

type Props = {
  connectionId: string;
  action: "create" | "alter" | "drop";
  database: string | undefined;
  onClose: () => void;
  onComplete: (action: "create" | "alter" | "drop", database: string) => void;
};

export function DatabaseOperationDialog({ connectionId, action, database, onClose, onComplete }: Props) {
  const [name, setName] = useState(database ?? "");
  const [characterSet, setCharacterSet] = useState("utf8mb4");
  const [collation, setCollation] = useState("");
  const [options, setOptions] = useState<DatabaseOperationOptions | null>(null);
  const [preview, setPreview] = useState<DatabaseOperationPreview | null>(null);
  const [pending, setPending] = useState<"options" | "preview" | "execute" | null>(null);
  const [error, setError] = useState("");
  useDatabaseNotice(error);
  const optionGeneration = useRef(0);
  const optionRequests = useRef(new Map<string, Promise<DatabaseOperationOptions>>());
  const mounted = useRef(true);

  const loadOptions = useCallback((request: LoadDatabaseOperationOptionsRequest) => {
    const key = JSON.stringify(request);
    const existing = optionRequests.current.get(key);
    if (existing) return existing;

    const pendingRequest = databaseData(commands.loadDatabaseOperationOptions(request));
    optionRequests.current.set(key, pendingRequest);
    const release = () => {
      if (optionRequests.current.get(key) === pendingRequest) optionRequests.current.delete(key);
    };
    void pendingRequest.then(release, release);
    return pendingRequest;
  }, []);

  const readOptions = useCallback((generation: number) => {
    void loadOptions({ connectionId, database: action === "create" ? null : database ?? null, characterSet: null })
      .then((result) => {
        if (!mounted.current || generation !== optionGeneration.current) return;
        const selectedSet = result.currentCharacterSet ?? result.characterSets.find((value) => value === "utf8mb4") ?? result.characterSets[0] ?? "";
        setOptions(result);
        setCharacterSet(selectedSet);
        setCollation(result.currentCollation ?? result.collations[0] ?? "");
      })
      .catch((cause: unknown) => {
        if (mounted.current && generation === optionGeneration.current) setError(databaseError(cause));
      })
      .finally(() => {
        if (mounted.current && generation === optionGeneration.current) setPending(null);
      });
  }, [action, connectionId, database, loadOptions]);

  const retryOptions = useCallback(() => {
    const generation = ++optionGeneration.current;
    setPending("options");
    setError("");
    readOptions(generation);
  }, [readOptions]);

  useEffect(() => {
    mounted.current = true;
    let active = true;
    const generation = ++optionGeneration.current;
    setPending(action === "drop" ? "preview" : "options");
    setError("");
    if (action === "drop") {
      const operation: DatabaseOperation = { type: "drop", database: database ?? "" };
      void databaseData(commands.previewDatabaseOperation({ connectionId, operation }))
        .then((result) => { if (active) setPreview(result); })
        .catch((cause: unknown) => { if (active) setError(databaseError(cause)); })
        .finally(() => { if (active) setPending(null); });
    } else readOptions(generation);
    return () => { active = false; mounted.current = false; optionGeneration.current += 1; };
  }, [action, connectionId, database, readOptions]);

  function operation(): DatabaseOperation {
    if (action === "create") return { type: "create", database: name, characterSet, collation };
    if (action === "alter") return { type: "alter", database: database ?? "", characterSet, collation };
    return { type: "drop", database: database ?? "" };
  }

  async function loadCollations(nextCharacterSet: string) {
    setCharacterSet(nextCharacterSet);
    setPreview(null);
    setError("");
    const generation = ++optionGeneration.current;
    setPending("options");
    try {
      const result = await loadOptions({ connectionId, database: null, characterSet: nextCharacterSet });
      if (!mounted.current || generation !== optionGeneration.current) return;
      setOptions((current) => current ? { ...current, collations: result.collations } : result);
      setCollation(result.collations[0] ?? "");
    } catch (cause) {
      if (mounted.current && generation === optionGeneration.current) setError(databaseError(cause));
    } finally {
      if (mounted.current && generation === optionGeneration.current) setPending(null);
    }
  }

  async function previewOperation() {
    setPreview(null);
    setPending("preview");
    setError("");
    try {
      const result = await databaseData(commands.previewDatabaseOperation({ connectionId, operation: operation() }));
      setPreview(result);
    } catch (cause) { setError(databaseError(cause)); }
    finally { if (mounted.current) setPending(null); }
  }

  async function execute() {
    if (!preview) return;
    setPending("execute");
    setError("");
    try {
      const result = await databaseData(commands.executeDatabaseOperation({ connectionId, operation: operation(), confirmationToken: preview.confirmationToken }));
      if (action !== "drop") showSaveSuccessToast(action === "create" ? "数据库已创建" : "数据库属性已保存");
      onComplete(action, result.database);
    } catch (cause) {
      setPreview(null);
      setError(databaseError(cause));
    } finally { if (mounted.current) setPending(null); }
  }

  const impact = preview?.impact;
  const title = action === "create" ? "新建数据库" : action === "alter" ? "编辑数据库属性" : "删除数据库";
  const description = action === "drop"
    ? preview
      ? `将永久删除数据库“${preview.target}”及其中 ${impact?.tables ?? 0} 张表、${impact?.views ?? 0} 个视图、${impact?.routines ?? 0} 个存储程序、${impact?.events ?? 0} 个事件和 ${impact?.triggers ?? 0} 个触发器。数据空间估算 ${impact?.dataBytes ?? "0"} 字节，索引空间估算 ${impact?.indexBytes ?? "0"} 字节。此操作不能撤销。`
      : "正在读取数据库对象与删除影响。"
    : action === "create"
      ? "使用当前连接账号创建数据库。字符集和排序规则必须受当前 MySQL 服务器支持。"
      : `修改“${database ?? ""}”的默认字符集和排序规则；现有表和数据不会被转换。`;

  return <Dialog.Root open onOpenChange={(open) => { if (!open && pending === null) onClose(); }}>
    <Dialog.Portal>
      <Dialog.Overlay className="dialog-overlay" />
      <Dialog.Content className="dialog-content database-scroll-surface database-operation-dialog" aria-describedby="database-operation-description">
        <div className="dialog-heading"><Dialog.Title>{title}</Dialog.Title><DialogCloseButton aria-label="关闭数据库操作窗口" disabled={pending !== null} /></div>
        {(pending === "options" || pending === "preview") && <span className="loading-state database-loading-overlay" role="status" aria-label="正在加载操作选项"><LoaderCircle className="is-spinning" size={18} /></span>}
        <Dialog.Description id="database-operation-description">{description}</Dialog.Description>
        {action !== "drop" && <form onSubmit={(event) => { event.preventDefault(); void previewOperation(); }}>
          <fieldset className="database-operation-dialog__fields" disabled={pending !== null}>
            {action === "create" && <label className="field-label">数据库名称<input autoFocus required maxLength={64} value={name} onChange={(event) => { setName(event.target.value); setPreview(null); }} /></label>}
            {action === "alter" && <label className="field-label">数据库名称<input value={database ?? ""} disabled readOnly /></label>}
            <label className="field-label">默认字符集<Select value={characterSet} onValueChange={(value) => { void loadCollations(value); }}><SelectTrigger aria-label="默认字符集"><SelectValue placeholder="选择字符集" /></SelectTrigger><SelectContent className="database-select-menu">{options?.characterSets.map((value) => <SelectItem key={value} value={value}>{value}</SelectItem>)}</SelectContent></Select></label>
            <label className="field-label">默认排序规则<Select value={collation} onValueChange={(value) => { setCollation(value); setPreview(null); }}><SelectTrigger aria-label="默认排序规则"><SelectValue placeholder="选择排序规则" /></SelectTrigger><SelectContent className="database-select-menu">{options?.collations.map((value) => <SelectItem key={value} value={value}>{value}</SelectItem>)}</SelectContent></Select></label>
          </fieldset>
        </form>}



        {preview && <section className="database-operation-dialog__preview" aria-label="操作预览"><strong>目标：{preview.target}</strong>{action === "alter" && <p>当前：{preview.currentCharacterSet} / {preview.currentCollation}<br />修改为：{characterSet} / {collation}</p>}{action === "drop" && <p>查询 Tab：{impact?.activeQueryTabs ?? 0}；删除后相关查询将无法继续访问此数据库。</p>}<pre><code>{preview.sql}</code></pre></section>}
        <div className="dialog-actions">
          <Dialog.Close className="button button--secondary" disabled={pending !== null}>取消</Dialog.Close>
          {action !== "drop" && !options && error && pending === null && <button className="button button--primary" onClick={retryOptions}>重试读取服务器选项</button>}
          {action === "drop" && !preview && error && pending === null && <button className="button button--primary" onClick={() => { void previewOperation(); }}>重试读取删除影响</button>}
          {action !== "drop" && !preview && <button className="button button--primary" disabled={pending !== null || !options || !collation} onClick={() => { void previewOperation(); }}>{pending === "preview" ? "正在预览…" : "预览操作"}</button>}
          {preview && <button className={`button button--${action === "drop" ? "destructive" : "primary"}`} disabled={pending !== null} onClick={() => { void execute(); }}>{pending === "execute" ? "正在执行…" : action === "drop" ? "确认删除数据库" : "确认执行"}</button>}
        </div>
      </Dialog.Content>
    </Dialog.Portal>
  </Dialog.Root>;
}
